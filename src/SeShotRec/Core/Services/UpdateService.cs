using System.Diagnostics;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Reflection;
using System.Text.Json;

namespace SeShotRec.Core.Services;

public enum UpdateCheckStatus
{
    UpToDate,
    UpdateAvailable,
    Failed
}

public sealed record ReleaseUpdateInfo(
    Version Version,
    string TagName,
    string ReleaseTitle,
    string ReleaseNotes,
    string HtmlUrl,
    string? InstallerDownloadUrl,
    string? InstallerFileName,
    long InstallerSizeBytes);

public sealed record UpdateCheckResult(
    UpdateCheckStatus Status,
    ReleaseUpdateInfo? Update = null,
    string? ErrorMessage = null);

public sealed class UpdateService : IDisposable
{
    private const string LatestReleaseApiUrl = "https://api.github.com/repos/c3h999/SeShotRec/releases/latest";
    private const string ReleasesPageFallbackUrl = "https://github.com/c3h999/SeShotRec/releases/latest";
    private const long MaxInstallerBytes = 350L * 1024 * 1024; // 350 MB safety cap
    private const long MinInstallerBytes = 512L * 1024;        // 512 KB sanity minimum

    private static readonly HashSet<string> TrustedHosts = new(StringComparer.OrdinalIgnoreCase)
    {
        "github.com",
        "api.github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
        "github-releases.githubusercontent.com"
    };

    private readonly HttpClient _http;
    private bool _disposed;

    public static Version CurrentVersion
    {
        get
        {
            Version? v = Assembly.GetExecutingAssembly().GetName().Version;
            return v is not null
                ? new Version(Math.Max(0, v.Major), Math.Max(0, v.Minor), Math.Max(0, v.Build))
                : new Version(1, 0, 0);
        }
    }

    public static string CurrentVersionDisplay => $"v{CurrentVersion.Major}.{CurrentVersion.Minor}.{CurrentVersion.Build}";

    public UpdateService()
    {
        var handler = new SocketsHttpHandler
        {
            AllowAutoRedirect = false,
            AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate
        };

        _http = new HttpClient(handler)
        {
            Timeout = TimeSpan.FromMinutes(5)
        };
        _http.DefaultRequestHeaders.UserAgent.Add(new ProductInfoHeaderValue("SeShotRec", $"{CurrentVersion.Major}.{CurrentVersion.Minor}.{CurrentVersion.Build}"));
        _http.DefaultRequestHeaders.Accept.Add(new MediaTypeWithQualityHeaderValue("application/vnd.github+json"));
    }

    public async Task<UpdateCheckResult> CheckForUpdateAsync(CancellationToken cancellationToken = default)
    {
        try
        {
            using var cts = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
            cts.CancelAfter(TimeSpan.FromSeconds(12));

            using HttpResponseMessage response = await SendTrustedGetAsync(LatestReleaseApiUrl, HttpCompletionOption.ResponseContentRead, cts.Token);
            if (!response.IsSuccessStatusCode)
            {
                return new UpdateCheckResult(
                    UpdateCheckStatus.Failed,
                    ErrorMessage: $"Сервер GitHub вернул код {(int)response.StatusCode}.");
            }

            string json = await response.Content.ReadAsStringAsync(cts.Token);
            ReleaseUpdateInfo? latest = ParseLatestReleaseJson(json);
            if (latest is null)
            {
                return new UpdateCheckResult(
                    UpdateCheckStatus.Failed,
                    ErrorMessage: "Не удалось разобрать информацию о релизе.");
            }

            if (latest.Version > CurrentVersion)
            {
                return new UpdateCheckResult(UpdateCheckStatus.UpdateAvailable, latest);
            }

            return new UpdateCheckResult(UpdateCheckStatus.UpToDate, latest);
        }
        catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
        {
            return new UpdateCheckResult(UpdateCheckStatus.Failed, ErrorMessage: "Превышено время ожидания ответа GitHub.");
        }
        catch (HttpRequestException)
        {
            return new UpdateCheckResult(UpdateCheckStatus.Failed, ErrorMessage: "Нет подключения к GitHub. Проверьте интернет.");
        }
        catch (Exception ex)
        {
            return new UpdateCheckResult(UpdateCheckStatus.Failed, ErrorMessage: ex.Message);
        }
    }

    public async Task<string> DownloadInstallerAsync(
        ReleaseUpdateInfo update,
        IProgress<double>? progress = null,
        CancellationToken cancellationToken = default)
    {
        if (string.IsNullOrWhiteSpace(update.InstallerDownloadUrl) || !IsTrustedReleaseUrl(update.InstallerDownloadUrl))
        {
            throw new InvalidOperationException("Ссылка на установщик не прошла проверку безопасности.");
        }

        string safeName = SanitizeInstallerFileName(update.InstallerFileName, update.TagName);
        string updateDir = Path.Combine(Path.GetTempPath(), "SeShotRec_Updates");
        Directory.CreateDirectory(updateDir);

        string finalPath = Path.Combine(updateDir, safeName);
        string partPath = finalPath + ".part";

        try
        {
            using HttpResponseMessage response = await SendTrustedGetAsync(
                update.InstallerDownloadUrl,
                HttpCompletionOption.ResponseHeadersRead,
                cancellationToken);

            response.EnsureSuccessStatusCode();

            long totalBytes = response.Content.Headers.ContentLength ?? update.InstallerSizeBytes;
            if (totalBytes > MaxInstallerBytes)
            {
                throw new InvalidOperationException("Размер загружаемого файла превышает допустимый предел.");
            }

            await using (Stream remote = await response.Content.ReadAsStreamAsync(cancellationToken))
            await using (var local = new FileStream(partPath, FileMode.Create, FileAccess.Write, FileShare.None, 81920, useAsync: true))
            {
                byte[] buffer = new byte[81920];
                long downloaded = 0;
                int read;

                while ((read = await remote.ReadAsync(buffer, cancellationToken)) > 0)
                {
                    downloaded += read;
                    if (downloaded > MaxInstallerBytes)
                    {
                        throw new InvalidOperationException("Размер загружаемого файла превышает допустимый предел.");
                    }

                    await local.WriteAsync(buffer.AsMemory(0, read), cancellationToken);

                    if (totalBytes > 0)
                    {
                        progress?.Report(Math.Clamp(downloaded * 100.0 / totalBytes, 0, 100));
                    }
                }
            }

            ValidateDownloadedExecutable(partPath);
            File.Move(partPath, finalPath, overwrite: true);
            progress?.Report(100.0);
            return finalPath;
        }
        catch
        {
            try { if (File.Exists(partPath)) File.Delete(partPath); } catch { }
            throw;
        }
    }

    public static void LaunchInstaller(string installerPath)
    {
        if (!File.Exists(installerPath))
            throw new FileNotFoundException("Файл установщика не найден.", installerPath);

        Process.Start(new ProcessStartInfo(installerPath) { UseShellExecute = true });
    }

    public static void OpenReleasePage(string? htmlUrl)
    {
        string target = IsTrustedReleaseUrl(htmlUrl) ? htmlUrl! : ReleasesPageFallbackUrl;
        Process.Start(new ProcessStartInfo(target) { UseShellExecute = true });
    }

    public static bool IsTrustedReleaseUrl(string? url)
    {
        if (string.IsNullOrWhiteSpace(url)) return false;
        if (!Uri.TryCreate(url, UriKind.Absolute, out Uri? uri)) return false;
        if (!string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase)) return false;
        return TrustedHosts.Contains(uri.Host);
    }

    public static bool TryParseReleaseVersion(string? raw, out Version version)
    {
        version = new Version(0, 0, 0);
        if (string.IsNullOrWhiteSpace(raw)) return false;

        string cleaned = raw.Trim();
        if (cleaned.StartsWith('v') || cleaned.StartsWith('V'))
            cleaned = cleaned[1..];

        // Ignore pre-release suffixes like -beta.1, -rc1
        if (cleaned.Contains('-') || cleaned.Contains('+'))
            return false;

        if (!Version.TryParse(cleaned, out Version? parsed) || parsed is null)
            return false;

        version = new Version(
            Math.Max(0, parsed.Major),
            Math.Max(0, parsed.Minor),
            Math.Max(0, parsed.Build));
        return true;
    }

    public static ReleaseUpdateInfo? ParseLatestReleaseJson(string json)
    {
        using JsonDocument doc = JsonDocument.Parse(json);
        JsonElement root = doc.RootElement;

        if (root.TryGetProperty("draft", out JsonElement draftEl) && draftEl.ValueKind == JsonValueKind.True)
            return null;
        if (root.TryGetProperty("prerelease", out JsonElement preEl) && preEl.ValueKind == JsonValueKind.True)
            return null;

        string tagName = root.TryGetProperty("tag_name", out JsonElement tagEl) ? tagEl.GetString() ?? string.Empty : string.Empty;
        if (!TryParseReleaseVersion(tagName, out Version version))
            return null;

        string title = root.TryGetProperty("name", out JsonElement nameEl) && !string.IsNullOrWhiteSpace(nameEl.GetString())
            ? nameEl.GetString()!
            : $"SeShotRec {tagName}";

        string body = root.TryGetProperty("body", out JsonElement bodyEl)
            ? bodyEl.GetString() ?? string.Empty
            : string.Empty;

        string htmlUrl = root.TryGetProperty("html_url", out JsonElement urlEl)
            ? urlEl.GetString() ?? ReleasesPageFallbackUrl
            : ReleasesPageFallbackUrl;
        if (!IsTrustedReleaseUrl(htmlUrl))
            htmlUrl = ReleasesPageFallbackUrl;

        string? installerUrl = null;
        string? installerName = null;
        long installerSize = 0;

        if (root.TryGetProperty("assets", out JsonElement assetsEl) && assetsEl.ValueKind == JsonValueKind.Array)
        {
            foreach (JsonElement asset in assetsEl.EnumerateArray())
            {
                string? assetName = asset.TryGetProperty("name", out JsonElement an) ? an.GetString() : null;
                string? dlUrl = asset.TryGetProperty("browser_download_url", out JsonElement du) ? du.GetString() : null;
                long size = asset.TryGetProperty("size", out JsonElement sz) && sz.TryGetInt64(out long s) ? s : 0;

                if (!string.IsNullOrWhiteSpace(assetName) &&
                    assetName.StartsWith("SeShotRec-Setup-", StringComparison.OrdinalIgnoreCase) &&
                    assetName.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) &&
                    IsTrustedReleaseUrl(dlUrl))
                {
                    installerUrl = dlUrl;
                    installerName = assetName;
                    installerSize = size;
                    break;
                }
            }
        }

        return new ReleaseUpdateInfo(
            Version: version,
            TagName: tagName,
            ReleaseTitle: title,
            ReleaseNotes: body.Trim(),
            HtmlUrl: htmlUrl,
            InstallerDownloadUrl: installerUrl,
            InstallerFileName: installerName,
            InstallerSizeBytes: installerSize);
    }

    private async Task<HttpResponseMessage> SendTrustedGetAsync(
        string url,
        HttpCompletionOption completionOption,
        CancellationToken cancellationToken)
    {
        string currentUrl = url;
        for (int hop = 0; hop < 4; hop++)
        {
            if (!IsTrustedReleaseUrl(currentUrl))
            {
                throw new InvalidOperationException("Перенаправление на недоверенный хост заблокировано.");
            }

            using var req = new HttpRequestMessage(HttpMethod.Get, currentUrl);
            HttpResponseMessage resp = await _http.SendAsync(req, completionOption, cancellationToken);

            if ((int)resp.StatusCode is >= 300 and <= 399 && resp.Headers.Location is not null)
            {
                Uri next = resp.Headers.Location.IsAbsoluteUri
                    ? resp.Headers.Location
                    : new Uri(new Uri(currentUrl), resp.Headers.Location);
                resp.Dispose();
                currentUrl = next.ToString();
                continue;
            }

            return resp;
        }

        throw new InvalidOperationException("Слишком много перенаправлений при загрузке обновления.");
    }

    private static void ValidateDownloadedExecutable(string filePath)
    {
        var fi = new FileInfo(filePath);
        if (!fi.Exists || fi.Length < MinInstallerBytes)
        {
            throw new InvalidOperationException("Загруженный файл установщика повреждён или неполон.");
        }

        byte[] header = new byte[2];
        using (var fs = new FileStream(filePath, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            if (fs.Read(header, 0, 2) < 2 || header[0] != 0x4D || header[1] != 0x5A) // "MZ"
            {
                throw new InvalidOperationException("Загруженный файл не является корректным установщиком Windows.");
            }
        }
    }

    private static string SanitizeInstallerFileName(string? fileName, string tagName)
    {
        string candidate = Path.GetFileName(fileName ?? string.Empty);
        if (string.IsNullOrWhiteSpace(candidate) ||
            !candidate.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ||
            candidate.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
        {
            string safeTag = string.Concat(tagName.Where(c => char.IsLetterOrDigit(c) || c == '.' || c == '-'));
            candidate = $"SeShotRec-Setup-{safeTag}.exe";
        }
        return candidate;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _http.Dispose();
    }
}
