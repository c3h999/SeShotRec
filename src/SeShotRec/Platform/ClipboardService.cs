using System.Collections.Specialized;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Media.Imaging;

namespace SeShotRec.Platform;

public static class ClipboardService
{
    private const int MaxRetries = 5;
    private const int RetryDelayMs = 35;

    public static void CopyImage(BitmapSource image)
    {
        using var pngStream = new MemoryStream();
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(image));
        encoder.Save(pngStream);

        byte[] pngBytes = pngStream.ToArray();

        ExecuteWithRetry(() =>
        {
            var data = new DataObject();
            data.SetImage(image);
            data.SetData("PNG", new MemoryStream(pngBytes, writable: false));
            Clipboard.SetDataObject(data, copy: true);
        });
    }

    public static void CopyFile(string filePath)
    {
        if (string.IsNullOrWhiteSpace(filePath) || !File.Exists(filePath)) return;
        var files = new StringCollection { filePath };
        ExecuteWithRetry(() => Clipboard.SetFileDropList(files));
    }

    public static void CopyText(string text)
    {
        if (!string.IsNullOrEmpty(text))
        {
            ExecuteWithRetry(() => Clipboard.SetText(text));
        }
    }

    private static void ExecuteWithRetry(Action action)
    {
        for (int attempt = 1; attempt <= MaxRetries; attempt++)
        {
            try
            {
                action();
                return;
            }
            catch (COMException) when (attempt < MaxRetries)
            {
                Thread.Sleep(RetryDelayMs);
            }
        }
    }
}
