# <img src="docs/screenshots/logo.png" alt="SeShotRec" width="32" align="absmiddle" /> SeShotRec

Скриншотер и видеорекордер экрана для Windows 10/11.

![Выделение области и инструменты поверх скриншота](docs/screenshots/overlay.png)

## Возможности

- Захват и заморозка экрана по горячей клавише (`PrintScreen` / `Ctrl+Shift+1`), поддержка нескольких мониторов и `Per-Monitor DPI v2`.
- Выделение области мышью (перемещение, изменение размера за 8 маркеров и по граням рамки, выбор всего экрана по `Ctrl+A`).
- Инструменты поверх скриншота: **Кисть**, **Линия**, **Стрелка**, **Размытие**, выбор цвета и толщины, **Назад / Вперёд** (`Ctrl+Z` / `Ctrl+Y`).
- Сохранение скриншота в `PNG` / `JPEG` (`Ctrl+S` / `Ctrl+Shift+S`) и копирование в буфер обмена (`Ctrl+C` / `Enter`).
- Запись видео выделенной области или всего экрана в `MP4 (H.264 + AAC)`:
  - прозрачная для кликов рамка и панель управления, скрытые от захвата (`WDA_EXCLUDEFROMCAPTURE`);
  - пауза и продолжение записи с объединением сегментов;
  - запись системного звука (WASAPI Loopback) и микрофона с сохранением состояния переключателей;
  - выбор 30/60 FPS, качества и аппаратного кодировщика (`NVENC` / `QSV` / `AMF` с фолбэком на `libx264`).
- Раздельные папки сохранения для скриншотов и видео, переназначение горячих клавиш, отключение уведомлений, автозапуск, опциональный запуск с правами администратора, автообновление с GitHub и удаление программы из настроек.

## Интерфейс

![Меню в трее, панель записи видео и уведомление о сохранении](docs/screenshots/recording-and-tray.png)

<p align="center">
  <img src="docs/screenshots/settings.png" alt="Окно настроек SeShotRec" width="600" />
</p>

## Горячие клавиши

| Действие | Комбинация |
|---|---|
| Выделить область / Скриншот | `PrintScreen` (резерв: `Ctrl+Shift+1`) |
| Записать весь экран | `Ctrl+Shift+R` |
| Пауза / Продолжить запись | `Ctrl+Shift+P` |
| Остановить запись | `Ctrl+Shift+S` |
| Весь экран (в оверлее) | `Ctrl+A` |
| Сохранить / Сохранить как / Копировать | `Ctrl+S` / `Ctrl+Shift+S` / `Ctrl+C` |

## Установка

1. Скачайте **`SeShotRec-Setup-1.0.5-win-x64.exe`** (установщик) или **`SeShotRec-Portable-1.0.5-win-x64.exe`** (без установки) со страницы [Releases](../../releases).
2. Для записи видео требуется [FFmpeg](https://ffmpeg.org/) (установщик может поставить его автоматически через `winget`, либо выполните `winget install Gyan.FFmpeg.Essentials`).

## Сборка из исходников

Требуется Windows 10/11 и [.NET 8 SDK](https://dotnet.microsoft.com/download/dotnet/8.0).

```powershell
dotnet build SeShotRec.sln --configuration Release
dotnet test SeShotRec.sln --configuration Release --filter "Category!=Integration"
.\scripts\build-release.ps1
```

## Лицензия

[MIT](LICENSE) · Сторонние компоненты: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)
