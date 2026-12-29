using System.Drawing;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using SeShotRec.Capture;
using SeShotRec.Capture.Annotations;
using SeShotRec.Core.Models;
using SeShotRec.Core.Services;
using SeShotRec.Platform;
using SeShotRec.Recording;
using Xunit;
using WpfColor = System.Windows.Media.Color;
using WpfPoint = System.Windows.Point;

namespace SeShotRec.Tests;

public sealed class CoreLogicTests
{
    [Fact]
    public void CaptureRegion_ToEvenVideoRegion_AlignsOddDimensionsAndClampsToVirtualScreen()
    {
        var bounds = new CaptureRegion(-1920, 0, 3840, 1080);
        var oddRegion = new CaptureRegion(-1925, 10, 501, 303);

        CaptureRegion even = oddRegion.ToEvenVideoRegion(bounds);

        Assert.Equal(-1920, even.X);
        Assert.Equal(10, even.Y);
        Assert.Equal(500, even.Width);
        Assert.Equal(302, even.Height);
        Assert.Equal(0, even.Width % 2);
        Assert.Equal(0, even.Height % 2);
    }

    [Theory]
    [InlineData("PrintScreen", true)]
    [InlineData("Ctrl+Shift+R", true)]
    [InlineData("Ctrl+Shift+1", true)]
    [InlineData("Alt+F10", true)]
    [InlineData("", false)]
    [InlineData("InvalidMod+A", false)]
    public void HotkeyManager_TryParseHotkey_ValidatesFormats(string text, bool expected)
    {
        bool parsed = HotkeyManager.TryParseHotkey(text, out _, out uint vk);
        Assert.Equal(expected, parsed);
        if (expected) Assert.True(vk > 0);
    }

    [Fact]
    public void HotkeyManager_FormatHotkey_FormatsCombinations()
    {
        string formatted = HotkeyManager.FormatHotkey(ModifierKeys.Control | ModifierKeys.Shift, Key.R);
        Assert.Equal("Ctrl+Shift+R", formatted);

        string prtsc = HotkeyManager.FormatHotkey(ModifierKeys.None, Key.Snapshot);
        Assert.Equal("PrintScreen", prtsc);
    }

    [Fact]
    public void ArrowGeometryHelper_ComputesValidHeadAndRejectsTinyArrows()
    {
        Assert.False(ArrowGeometryHelper.TryCompute(10, 10, 10.5, 10.5, 3, 12, out _));

        Assert.True(ArrowGeometryHelper.TryCompute(0, 0, 100, 0, 4, 12, out ArrowGeometry g));
        Assert.True(g.ShaftEndX < 100 && g.ShaftEndX > 0);
        Assert.Equal(0, g.ShaftEndY, precision: 5);
        Assert.True(g.LeftWingY > 0);
        Assert.True(g.RightWingY < 0);
        Assert.Equal(-g.LeftWingY, g.RightWingY, precision: 5);
    }

    [Fact]
    public void ImageExporter_RenderAnnotatedRegion_RendersAllActiveToolsIncludingBlur()
    {
        using var bmp = new Bitmap(400, 300, System.Drawing.Imaging.PixelFormat.Format32bppPArgb);
        using (Graphics g = Graphics.FromImage(bmp))
        {
            g.Clear(System.Drawing.Color.Navy);
            g.FillRectangle(System.Drawing.Brushes.Yellow, 50, 50, 120, 80);
        }

        var displaySource = ScreenCaptureService.ConvertBitmapToBitmapSource(bmp);
        using var screen = new CapturedScreen(new CaptureRegion(0, 0, 400, 300), (Bitmap)bmp.Clone(), displaySource);

        var penItem = new AnnotationItem { Tool = AnnotationTool.Pen, Color = Colors.Yellow, Thickness = 3 };
        penItem.Points.Add(new WpfPoint(20, 20));
        penItem.Points.Add(new WpfPoint(80, 40));
        penItem.Points.Add(new WpfPoint(120, 90));

        var items = new List<AnnotationItem>
        {
            penItem,
            new() { Tool = AnnotationTool.Line, Color = Colors.Cyan, Thickness = 3, Start = new WpfPoint(15, 25), End = new WpfPoint(170, 25) },
            new() { Tool = AnnotationTool.Blur, Start = new WpfPoint(40, 40), End = new WpfPoint(160, 120) },
            new() { Tool = AnnotationTool.Arrow, Color = WpfColor.FromRgb(0, 255, 0), Thickness = 4, Start = new WpfPoint(10, 10), End = new WpfPoint(100, 100) }
        };

        var regionPx = new CaptureRegion(10, 10, 200, 200);
        var selectionDip = new Rect(10, 10, 200, 200);

        using Bitmap rendered = ImageExporter.RenderAnnotatedRegion(screen, regionPx, selectionDip, items);

        Assert.Equal(200, rendered.Width);
        Assert.Equal(200, rendered.Height);

        string tempPng = Path.Combine(Path.GetTempPath(), $"seshotrec_test_{Guid.NewGuid():N}.png");
        try
        {
            ImageExporter.SaveToFile(rendered, tempPng);
            Assert.True(File.Exists(tempPng));
            Assert.True(new FileInfo(tempPng).Length > 100);
        }
        finally
        {
            if (File.Exists(tempPng)) File.Delete(tempPng);
        }
    }

    [Theory]
    [InlineData("h264_nvenc", VideoQualityPreset.High, "h264_nvenc")]
    [InlineData("h264_qsv", VideoQualityPreset.Medium, "h264_qsv")]
    [InlineData("h264_amf", VideoQualityPreset.Compact, "h264_amf")]
    [InlineData("libx264", VideoQualityPreset.High, "libx264")]
    public void FfmpegProcessManager_BuildEncoderArgsList_MatchesSelectedEncoder(
        string encoder, VideoQualityPreset quality, string expectedToken)
    {
        IReadOnlyList<string> args = FfmpegProcessManager.BuildEncoderArgsList(encoder, quality);
        Assert.Contains(expectedToken, args);
    }

    [Fact]
    public void SettingsService_NormalizesInvalidValuesAndPersistsAtomically()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"seshotrec_cfg_{Guid.NewGuid():N}");
        string cfgPath = Path.Combine(tempDir, "settings.json");
        try
        {
            var svc = new SettingsService(cfgPath);
            var updated = svc.Current.Clone();
            updated.ScreenshotsFolder = Path.Combine(tempDir, "Shots");
            updated.VideosFolder = Path.Combine(tempDir, "Videos");
            updated.VideoFps = -5; // invalid -> should normalize to 30
            updated.ImageFormat = "bmp"; // unsupported -> should normalize to png
            updated.ShowNotifications = false;
            updated.RunAsAdministrator = true;
            svc.Save(updated);

            svc.UpdateAudioPreferences(recordSystemAudio: true, recordMicrophone: false);

            var reloaded = new SettingsService(cfgPath);
            Assert.Equal(30, reloaded.Current.VideoFps);
            Assert.Equal("png", reloaded.Current.ImageFormat);
            Assert.False(reloaded.Current.ShowNotifications);
            Assert.True(reloaded.Current.RunAsAdministrator);
            Assert.True(reloaded.Current.RecordSystemAudio);
            Assert.False(reloaded.Current.RecordMicrophone);
            Assert.Equal(Path.Combine(tempDir, "Shots"), reloaded.Current.ScreenshotsFolder);
            Assert.Equal(Path.Combine(tempDir, "Videos"), reloaded.Current.VideosFolder);
        }
        finally
        {
            if (Directory.Exists(tempDir)) Directory.Delete(tempDir, recursive: true);
        }
    }

    [Theory]
    [InlineData(@"C:\Users\Test\AppData\Local\Programs\SeShotRec", true)]
    [InlineData(@"D:\Apps\SeShotRec", true)]
    [InlineData(@"D:\", false)]
    [InlineData(@"C:\Users\Test\AppData\Local\Programs\OtherApp", false)]
    [InlineData(@"C:\Repo\SeShotRec\src\SeShotRec\bin\Release\net8.0-windows10.0.19041.0", false)]
    public void UninstallerService_IsSafeInstallDirectory_PreventsUnsafeDeletes(string path, bool expected)
    {
        Assert.Equal(expected, UninstallerService.IsSafeInstallDirectory(path));
    }

    [Theory]
    [InlineData("v1.0.4", true, "1.0.4")]
    [InlineData("1.2.3", true, "1.2.3")]
    [InlineData("V2.0.0", true, "2.0.0")]
    [InlineData("v1.0.4-beta.1", false, "0.0.0")]
    [InlineData("", false, "0.0.0")]
    [InlineData("invalid", false, "0.0.0")]
    public void UpdateService_TryParseReleaseVersion_ValidatesTags(string tag, bool expected, string expectedVer)
    {
        bool ok = UpdateService.TryParseReleaseVersion(tag, out Version parsed);
        Assert.Equal(expected, ok);
        if (expected) Assert.Equal(Version.Parse(expectedVer), parsed);
    }

    [Theory]
    [InlineData("https://api.github.com/repos/c3h999/SeShotRec/releases/latest", true)]
    [InlineData("https://github.com/c3h999/SeShotRec/releases/download/v1.0.4/SeShotRec-Setup-1.0.4-win-x64.exe", true)]
    [InlineData("https://release-assets.githubusercontent.com/github-production-release-asset/123", true)]
    [InlineData("http://github.com/c3h999/SeShotRec", false)]
    [InlineData("https://evil.example.com/SeShotRec-Setup.exe", false)]
    [InlineData("file:///C:/Windows/System32/cmd.exe", false)]
    public void UpdateService_IsTrustedReleaseUrl_AllowsOnlyTrustedGitHubHttpsHosts(string url, bool expected)
    {
        Assert.Equal(expected, UpdateService.IsTrustedReleaseUrl(url));
    }

    [Fact]
    public void UpdateService_ParseLatestReleaseJson_ExtractsSetupInstallerAndIgnoresPrerelease()
    {
        const string validJson = """
        {
          "tag_name": "v1.0.9",
          "name": "SeShotRec v1.0.9",
          "body": "## Что нового\n- Автообновление",
          "html_url": "https://github.com/c3h999/SeShotRec/releases/tag/v1.0.9",
          "draft": false,
          "prerelease": false,
          "assets": [
            {
              "name": "SeShotRec-Portable-1.0.9-win-x64.exe",
              "browser_download_url": "https://github.com/c3h999/SeShotRec/releases/download/v1.0.9/SeShotRec-Portable-1.0.9-win-x64.exe",
              "size": 78000000
            },
            {
              "name": "SeShotRec-Setup-1.0.9-win-x64.exe",
              "browser_download_url": "https://github.com/c3h999/SeShotRec/releases/download/v1.0.9/SeShotRec-Setup-1.0.9-win-x64.exe",
              "size": 150000000
            }
          ]
        }
        """;

        ReleaseUpdateInfo? info = UpdateService.ParseLatestReleaseJson(validJson);
        Assert.NotNull(info);
        Assert.Equal(new Version(1, 0, 9), info!.Version);
        Assert.Equal("v1.0.9", info.TagName);
        Assert.Equal("SeShotRec-Setup-1.0.9-win-x64.exe", info.InstallerFileName);
        Assert.Contains("SeShotRec-Setup-1.0.9-win-x64.exe", info.InstallerDownloadUrl);

        const string draftJson = """{"tag_name":"v1.1.0","draft":true,"prerelease":false,"assets":[]}""";
        Assert.Null(UpdateService.ParseLatestReleaseJson(draftJson));
    }

    [Fact]
    public void SettingsService_PostponeUpdate_PersistsAndChecksExpiry()
    {
        string tempDir = Path.Combine(Path.GetTempPath(), $"seshotrec_upd_{Guid.NewGuid():N}");
        string cfgPath = Path.Combine(tempDir, "settings.json");
        try
        {
            var svc = new SettingsService(cfgPath);
            Assert.False(svc.IsUpdatePostponed("v1.0.9"));

            svc.PostponeUpdate("v1.0.9", TimeSpan.FromDays(3));
            Assert.True(svc.IsUpdatePostponed("v1.0.9"));
            Assert.False(svc.IsUpdatePostponed("v1.0.10"));

            var reloaded = new SettingsService(cfgPath);
            Assert.True(reloaded.IsUpdatePostponed("v1.0.9"));
            Assert.False(reloaded.IsUpdatePostponed("v1.0.10"));
        }
        finally
        {
            if (Directory.Exists(tempDir)) Directory.Delete(tempDir, recursive: true);
        }
    }

    [Fact]
    public void IconoirIcons_AllRegisteredIconsParseCleanlyInWpf()
    {
        var type = typeof(SeShotRec.UI.Controls.IconoirIcon).Assembly.GetType("SeShotRec.UI.Controls.IconoirIconData");
        Assert.NotNull(type);
        var field = type!.GetField("Icons");
        Assert.NotNull(field);
        var dict = (System.Collections.IDictionary)field!.GetValue(null)!;
        Assert.True(dict.Count >= 35);

        foreach (System.Collections.DictionaryEntry entry in dict)
        {
            var prims = (Array)entry.Value!;
            Assert.True(prims.Length > 0, $"Icon '{entry.Key}' has no primitives.");
            foreach (object? p in prims)
            {
                var dataProp = p?.GetType().GetProperty("Data");
                if (dataProp is not null)
                {
                    string d = (string)dataProp.GetValue(p)!;
                    var geo = Geometry.Parse(d);
                    Assert.NotNull(geo);
                }
            }
        }
    }

    [Fact]
    [Trait("Category", "Integration")]
    public async Task FfmpegVideoRecorder_EndToEnd_RecordsRegionWithPauseResumeAndAudio()
    {
        var manager = new FfmpegProcessManager();
        string? ffmpeg = manager.ResolveFfmpegPath();
        Assert.False(string.IsNullOrWhiteSpace(ffmpeg), "FFmpeg должен быть найден автоматически.");

        using var recorder = new FfmpegVideoRecorder(manager);
        string outMp4 = Path.Combine(Path.GetTempPath(), $"seshotrec_e2e_{Guid.NewGuid():N}.mp4");

        try
        {
            var options = new RecordingOptions
            {
                Region = new CaptureRegion(0, 0, 320, 240),
                OutputPath = outMp4,
                Fps = 30,
                Quality = VideoQualityPreset.Medium,
                Encoder = EncoderPreference.Auto,
                ShowCursor = true,
                RecordSystemAudio = true,
                RecordMicrophone = true
            };

            await recorder.StartAsync(options);
            await Task.Delay(700);
            await recorder.PauseAsync();
            Assert.True(recorder.IsPaused);
            await Task.Delay(250);
            await recorder.ResumeAsync();
            Assert.False(recorder.IsPaused);
            await Task.Delay(700);

            string saved = await recorder.StopAsync();
            Assert.Equal(outMp4, saved);
            Assert.True(File.Exists(saved), "Итоговый MP4 файл не создан.");
            Assert.True(new FileInfo(saved).Length > 5_000, "Итоговый MP4 файл слишком мал.");
        }
        finally
        {
            if (File.Exists(outMp4)) File.Delete(outMp4);
        }
    }
}
