//! Official Iconoir regular 24x24 vector icon geometry (MIT License, https://iconoir.com)
//! compiled directly to Direct2D `ID2D1PathGeometry` with zero external SVG dependencies.

use crate::d2d::D2dContext;
use std::collections::HashMap;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1Geometry, ID2D1PathGeometry, ID2D1RenderTarget, D2D1_ROUNDED_RECT,
};
use windows::Foundation::Numerics::Matrix3x2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    CursorPointer,
    EditPencil,
    Slash,
    ArrowUpRight,
    DotsGrid3x3,
    ViewGrid,
    Undo,
    Redo,
    VideoCamera,
    SoundHigh,
    SoundOff,
    Microphone,
    MicrophoneMute,
    Expand,
    Maximize,
    FloppyDisk,
    Copy,
    Xmark,
    LogOut,
    Pause,
    Play,
    Square,
    Trash,
    MoreVert,
    Drag,
    Folder,
    MediaImageFolder,
    MediaVideoFolder,
    MediaVideo,
    Movie,
    Camera,
    Screenshot,
    OpenNewWindow,
    Check,
    WarningCircle,
    KeyCommand,
    Settings,
    ControlSlider,
    Download,
    ShieldCheck,
    NavArrowDown,
    Refresh,
    RefreshDouble,
    CloudDownload,
}

enum IconPrim {
    Path(&'static str, bool),
    RoundedRect { x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32 },
}

enum CompiledPrim {
    Geometry(ID2D1PathGeometry, bool),
    RoundedRect(D2D1_ROUNDED_RECT),
}

pub struct IconCache {
    entries: HashMap<IconName, Vec<CompiledPrim>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn draw(
        &mut self,
        rt: &ID2D1RenderTarget,
        ctx: &D2dContext,
        icon: IconName,
        x: f32,
        y: f32,
        size: f32,
        color: D2D1_COLOR_F,
        stroke_width: f32,
    ) {
        let prims = self
            .entries
            .entry(icon)
            .or_insert_with(|| compile_icon(&ctx.factory, icon));

        let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&color, None) }) else {
            return;
        };

        let scale = size / 24.0;
        let nudge_x = if icon == IconName::Play { size * 0.04 } else { 0.0 };
        let stroke_in_24 = stroke_width / scale.max(0.01);

        let mut old_transform = Matrix3x2::identity();
        unsafe {
            rt.GetTransform(&mut old_transform);
            let m = Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: x + nudge_x,
                M32: y,
            };
            // Combine with existing transform (e.g. button press scale)
            let combined = multiply_matrix(m, old_transform);
            rt.SetTransform(&combined);

            for p in prims.iter() {
                match p {
                    CompiledPrim::Geometry(geo, filled) => {
                        let g: ID2D1Geometry = geo.clone().into();
                        if *filled {
                            // Iconoir dot primitives (DotsGrid3x3, MoreVert) use r=0.5 in 24x24
                            // with BOTH fill and stroke in the official SVG; stroking keeps them
                            // crisp full-brightness dots at 15px instead of sub-pixel specks.
                            rt.FillGeometry(&g, &brush, None);
                            rt.DrawGeometry(&g, &brush, stroke_in_24 * 0.75, &ctx.stroke_round);
                        } else {
                            rt.DrawGeometry(&g, &brush, stroke_in_24, &ctx.stroke_round);
                        }
                    }
                    CompiledPrim::RoundedRect(rr) => {
                        rt.DrawRoundedRectangle(rr, &brush, stroke_in_24, &ctx.stroke_round);
                    }
                }
            }
            rt.SetTransform(&old_transform);
        }
    }
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new()
    }
}

fn multiply_matrix(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

fn compile_icon(factory: &ID2D1Factory, icon: IconName) -> Vec<CompiledPrim> {
    let mut out = Vec::new();
    for prim in icon_primitives(icon) {
        match prim {
            IconPrim::Path(data, filled) => {
                if let Ok(geo) = parse_svg_path(factory, data, *filled) {
                    out.push(CompiledPrim::Geometry(geo, *filled));
                }
            }
            IconPrim::RoundedRect { x, y, w, h, rx, ry } => {
                out.push(CompiledPrim::RoundedRect(D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: *x,
                        top: *y,
                        right: *x + *w,
                        bottom: *y + *h,
                    },
                    radiusX: *rx,
                    radiusY: *ry,
                }));
            }
        }
    }
    out
}

/// Compact SVG path parser supporting Iconoir's absolute commands: M, L, H, V, C, Z.
fn parse_svg_path(
    factory: &ID2D1Factory,
    d: &str,
    filled: bool,
) -> Result<ID2D1PathGeometry, String> {
    let geo = unsafe { factory.CreatePathGeometry().map_err(|e| e.to_string())? };
    let sink = unsafe { geo.Open().map_err(|e| e.to_string())? };

    let bytes = d.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut cmd = b'M';
    let mut cur = D2D_POINT_2F { x: 0.0, y: 0.0 };
    let mut start = cur;
    let mut in_figure = false;

    let skip_sep = |idx: &mut usize| {
        while *idx < len && (bytes[*idx].is_ascii_whitespace() || bytes[*idx] == b',') {
            *idx += 1;
        }
    };

    let read_num = |idx: &mut usize| -> Option<f32> {
        skip_sep(idx);
        let begin = *idx;
        if *idx < len && (bytes[*idx] == b'-' || bytes[*idx] == b'+') {
            *idx += 1;
        }
        let mut seen_dot = false;
        while *idx < len {
            let b = bytes[*idx];
            if b.is_ascii_digit() {
                *idx += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                *idx += 1;
            } else {
                break;
            }
        }
        if *idx == begin {
            return None;
        }
        std::str::from_utf8(&bytes[begin..*idx]).ok()?.parse::<f32>().ok()
    };

    unsafe {
        while i < len {
            skip_sep(&mut i);
            if i >= len {
                break;
            }
            if bytes[i].is_ascii_alphabetic() {
                cmd = bytes[i];
                i += 1;
                if cmd == b'Z' || cmd == b'z' {
                    if in_figure {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        in_figure = false;
                        cur = start;
                    }
                    continue;
                }
            }

            match cmd {
                b'M' => {
                    let (Some(x), Some(y)) = (read_num(&mut i), read_num(&mut i)) else {
                        break;
                    };
                    if in_figure {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    cur = D2D_POINT_2F { x, y };
                    start = cur;
                    sink.BeginFigure(
                        cur,
                        if filled {
                            D2D1_FIGURE_BEGIN_FILLED
                        } else {
                            D2D1_FIGURE_BEGIN_HOLLOW
                        },
                    );
                    in_figure = true;
                    cmd = b'L';
                }
                b'L' => {
                    let (Some(x), Some(y)) = (read_num(&mut i), read_num(&mut i)) else {
                        break;
                    };
                    cur = D2D_POINT_2F { x, y };
                    if in_figure {
                        sink.AddLine(cur);
                    }
                }
                b'H' => {
                    let Some(x) = read_num(&mut i) else { break };
                    cur.x = x;
                    if in_figure {
                        sink.AddLine(cur);
                    }
                }
                b'V' => {
                    let Some(y) = read_num(&mut i) else { break };
                    cur.y = y;
                    if in_figure {
                        sink.AddLine(cur);
                    }
                }
                b'C' => {
                    let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x3), Some(y3)) = (
                        read_num(&mut i),
                        read_num(&mut i),
                        read_num(&mut i),
                        read_num(&mut i),
                        read_num(&mut i),
                        read_num(&mut i),
                    ) else {
                        break;
                    };
                    cur = D2D_POINT_2F { x: x3, y: y3 };
                    if in_figure {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: D2D_POINT_2F { x: x1, y: y1 },
                            point2: D2D_POINT_2F { x: x2, y: y2 },
                            point3: cur,
                        });
                    }
                }
                _ => {
                    i += 1;
                }
            }
        }

        if in_figure {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close().map_err(|e| e.to_string())?;
    }

    Ok(geo)
}

fn icon_primitives(icon: IconName) -> &'static [IconPrim] {
    use IconName::*;
    use IconPrim::*;
    match icon {
        CursorPointer => &[Path("M19.5027 9.96958C20.7073 10.4588 20.6154 12.1941 19.3658 12.5533L13.0605 14.3658L10.1807 20.2606C9.60996 21.4288 7.88499 21.218 7.6124 19.9468L4.67677 6.25646C4.44638 5.18204 5.5121 4.2878 6.53019 4.70126L19.5027 9.96958Z", false)],
        EditPencil => &[Path("M14.3632 5.65156L15.8431 4.17157C16.6242 3.39052 17.8905 3.39052 18.6716 4.17157L20.0858 5.58579C20.8668 6.36683 20.8668 7.63316 20.0858 8.41421L18.6058 9.8942M14.3632 5.65156L4.74749 15.2672C4.41542 15.5993 4.21079 16.0376 4.16947 16.5054L3.92738 19.2459C3.87261 19.8659 4.39148 20.3848 5.0115 20.33L7.75191 20.0879C8.21972 20.0466 8.65806 19.8419 8.99013 19.5099L18.6058 9.8942M14.3632 5.65156L18.6058 9.8942", false)],
        Slash => &[Path("M15 4L8 20", false)],
        ArrowUpRight => &[Path("M6.00005 19L19 5.99996M19 5.99996V18.48M19 5.99996H6.52005", false)],
        DotsGrid3x3 => &[
            Path("M5.5 6C5.77614 6 6 5.77614 6 5.5C6 5.22386 5.77614 5 5.5 5C5.22386 5 5 5.22386 5 5.5C5 5.77614 5.22386 6 5.5 6Z", true),
            Path("M5.5 12.5C5.77614 12.5 6 12.2761 6 12C6 11.7239 5.77614 11.5 5.5 11.5C5.22386 11.5 5 11.7239 5 12C5 12.2761 5.22386 12.5 5.5 12.5Z", true),
            Path("M5.5 19C5.77614 19 6 18.7761 6 18.5C6 18.2239 5.77614 18 5.5 18C5.22386 18 5 18.2239 5 18.5C5 18.7761 5.22386 19 5.5 19Z", true),
            Path("M12 6C12.2761 6 12.5 5.77614 12.5 5.5C12.5 5.22386 12.2761 5 12 5C11.7239 5 11.5 5.22386 11.5 5.5C11.5 5.77614 11.7239 6 12 6Z", true),
            Path("M12 12.5C12.2761 12.5 12.5 12.2761 12.5 12C12.5 11.7239 12.2761 11.5 12 11.5C11.7239 11.5 11.5 11.7239 11.5 12C11.5 12.2761 11.7239 12.5 12 12.5Z", true),
            Path("M12 19C12.2761 19 12.5 18.7761 12.5 18.5C12.5 18.2239 12.2761 18 12 18C11.7239 18 11.5 18.2239 11.5 18.5C11.5 18.7761 11.7239 19 12 19Z", true),
            Path("M18.5 6C18.7761 6 19 5.77614 19 5.5C19 5.22386 18.7761 5 18.5 5C18.2239 5 18 5.22386 18 5.5C18 5.77614 18.2239 6 18.5 6Z", true),
            Path("M18.5 12.5C18.7761 12.5 19 12.2761 19 12C19 11.7239 18.7761 11.5 18.5 11.5C18.2239 11.5 18 11.7239 18 12C18 12.2761 18.2239 12.5 18.5 12.5Z", true),
            Path("M18.5 19C18.7761 19 19 18.7761 19 18.5C19 18.2239 18.7761 18 18.5 18C18.2239 18 18 18.2239 18 18.5C18 18.7761 18.2239 19 18.5 19Z", true),
        ],
        ViewGrid => &[
            Path("M14 20.4V14.6C14 14.2686 14.2686 14 14.6 14H20.4C20.7314 14 21 14.2686 21 14.6V20.4C21 20.7314 20.7314 21 20.4 21H14.6C14.2686 21 14 20.7314 14 20.4Z", false),
            Path("M3 20.4V14.6C3 14.2686 3.26863 14 3.6 14H9.4C9.73137 14 10 14.2686 10 14.6V20.4C10 20.7314 9.73137 21 9.4 21H3.6C3.26863 21 3 20.7314 3 20.4Z", false),
            Path("M14 9.4V3.6C14 3.26863 14.2686 3 14.6 3H20.4C20.7314 3 21 3.26863 21 3.6V9.4C21 9.73137 20.7314 10 20.4 10H14.6C14.2686 10 14 9.73137 14 9.4Z", false),
            Path("M3 9.4V3.6C3 3.26863 3.26863 3 3.6 3H9.4C9.73137 3 10 3.26863 10 3.6V9.4C10 9.73137 9.73137 10 9.4 10H3.6C3.26863 10 3 9.73137 3 9.4Z", false),
        ],
        Undo => &[
            Path("M4.5 8C8.5 8 11 8 15 8C15 8 15 8 15 8C15 8 20 8 20 12.7059C20 18 15 18 15 18C11.5714 18 9.71429 18 6.28571 18", false),
            Path("M7.5 11.5C6.13317 10.1332 5.36683 9.36683 4 8C5.36683 6.63317 6.13317 5.86683 7.5 4.5", false),
        ],
        Redo => &[
            Path("M19.5 8C15.5 8 13 8 9 8C9 8 9 8 9 8C9 8 4 8 4 12.7059C4 18 9 18 9 18C12.4286 18 14.2857 18 17.7143 18", false),
            Path("M16.5 11.5C17.8668 10.1332 18.6332 9.36683 20 8C18.6332 6.63317 17.8668 5.86683 16.5 4.5", false),
        ],
        VideoCamera => &[Path("M15 12V16.4C15 16.7314 14.7314 17 14.4 17H3.6C3.26863 17 3 16.7314 3 16.4V7.6C3 7.26863 3.26863 7 3.6 7H14.4C14.7314 7 15 7.26863 15 7.6V12ZM15 12L20.0159 7.82009C20.4067 7.49443 21 7.77232 21 8.28103V15.719C21 16.2277 20.4067 16.5056 20.0159 16.1799L15 12Z", false)],
        SoundHigh => &[
            Path("M1 13.8571V10.1429C1 9.03829 1.89543 8.14286 3 8.14286H5.9C6.09569 8.14286 6.28708 8.08544 6.45046 7.97772L12.4495 4.02228C13.1144 3.5839 14 4.06075 14 4.85714V19.1429C14 19.9392 13.1144 20.4161 12.4495 19.9777L6.45046 16.0223C6.28708 15.9146 6.09569 15.8571 5.9 15.8571H3C1.89543 15.8571 1 14.9617 1 13.8571Z", false),
            Path("M17.5 7.5C17.5 7.5 19 9 19 11.5C19 14 17.5 15.5 17.5 15.5", false),
            Path("M20.5 4.5C20.5 4.5 23 7 23 11.5C23 16 20.5 18.5 20.5 18.5", false),
        ],
        SoundOff => &[
            Path("M18 14L20.0005 12M22 10L20.0005 12M20.0005 12L18 10M20.0005 12L22 14", false),
            Path("M2 13.8571V10.1429C2 9.03829 2.89543 8.14286 4 8.14286H6.9C7.09569 8.14286 7.28708 8.08544 7.45046 7.97772L13.4495 4.02228C14.1144 3.5839 15 4.06075 15 4.85714V19.1429C15 19.9392 14.1144 20.4161 13.4495 19.9777L7.45046 16.0223C7.28708 15.9146 7.09569 15.8571 6.9 15.8571H4C2.89543 15.8571 2 14.9617 2 13.8571Z", false),
        ],
        Microphone => &[
            RoundedRect { x: 9.0, y: 2.0, w: 6.0, h: 12.0, rx: 3.0, ry: 3.0 },
            Path("M5 10V11C5 14.866 8.13401 18 12 18V18V18C15.866 18 19 14.866 19 11V10", false),
            Path("M12 18V22M12 22H9M12 22H15", false),
        ],
        MicrophoneMute => &[
            Path("M3 3L21 21", false),
            Path("M9 9V9C9 11.7614 11.2386 14 14 14V14M15 10.5V5C15 3.34315 13.6569 2 12 2V2C10.3431 2 9 3.34315 9 5V5.5", false),
            Path("M5 10V11C5 14.866 8.13401 18 12 18V18V18C15.866 18 19 14.866 19 11V10", false),
            Path("M12 18V22M12 22H9M12 22H15", false),
        ],
        Expand => &[
            Path("M9 9L4 4M4 4V8M4 4H8", false),
            Path("M15 9L20 4M20 4V8M20 4H16", false),
            Path("M9 15L4 20M4 20V16M4 20H8", false),
            Path("M15 15L20 20M20 20V16M20 20H16", false),
        ],
        Maximize => &[
            Path("M7 4H4V7", false),
            Path("M17 4H20V7", false),
            Path("M7 20H4V17", false),
            Path("M17 20H20V17", false),
        ],
        FloppyDisk => &[
            Path("M3 19V5C3 3.89543 3.89543 3 5 3H16.1716C16.702 3 17.2107 3.21071 17.5858 3.58579L20.4142 6.41421C20.7893 6.78929 21 7.29799 21 7.82843V19C21 20.1046 20.1046 21 19 21H5C3.89543 21 3 20.1046 3 19Z", false),
            Path("M8.6 9H15.4C15.7314 9 16 8.73137 16 8.4V3.6C16 3.26863 15.7314 3 15.4 3H8.6C8.26863 3 8 3.26863 8 3.6V8.4C8 8.73137 8.26863 9 8.6 9Z", false),
            Path("M6 13.6V21H18V13.6C18 13.2686 17.7314 13 17.4 13H6.6C6.26863 13 6 13.2686 6 13.6Z", false),
        ],
        Copy => &[
            Path("M19.4 20H9.6C9.26863 20 9 19.7314 9 19.4V9.6C9 9.26863 9.26863 9 9.6 9H19.4C19.7314 9 20 9.26863 20 9.6V19.4C20 19.7314 19.7314 20 19.4 20Z", false),
            Path("M15 9V4.6C15 4.26863 14.7314 4 14.4 4H4.6C4.26863 4 4 4.26863 4 4.6V14.4C4 14.7314 4.26863 15 4.6 15H9", false),
        ],
        Xmark => &[Path("M6.75827 17.2426L12.0009 12M17.2435 6.75736L12.0009 12M12.0009 12L6.75827 6.75736M12.0009 12L17.2435 17.2426", false)],
        LogOut => &[
            Path("M12 12H19M19 12L16 15M19 12L16 9", false),
            Path("M19 6V5C19 3.89543 18.1046 3 17 3H7C5.89543 3 5 3.89543 5 5V19C5 20.1046 5.89543 21 7 21H17C18.1046 21 19 20.1046 19 19V18", false),
        ],
        Pause => &[
            Path("M6 18.4V5.6C6 5.26863 6.26863 5 6.6 5H9.4C9.73137 5 10 5.26863 10 5.6V18.4C10 18.7314 9.73137 19 9.4 19H6.6C6.26863 19 6 18.7314 6 18.4Z", false),
            Path("M14 18.4V5.6C14 5.26863 14.2686 5 14.6 5H17.4C17.7314 5 18 5.26863 18 5.6V18.4C18 18.7314 17.7314 19 17.4 19H14.6C14.2686 19 14 18.7314 14 18.4Z", false),
        ],
        Play => &[Path("M6.90588 4.53682C6.50592 4.2998 6 4.58808 6 5.05299V18.947C6 19.4119 6.50592 19.7002 6.90588 19.4632L18.629 12.5162C19.0211 12.2838 19.0211 11.7162 18.629 11.4838L6.90588 4.53682Z", false)],
        Square => &[Path("M21 3.6V20.4C21 20.7314 20.7314 21 20.4 21H3.6C3.26863 21 3 20.7314 3 20.4V3.6C3 3.26863 3.26863 3 3.6 3H20.4C20.7314 3 21 3.26863 21 3.6Z", false)],
        Trash => &[
            Path("M20 9L18.005 20.3463C17.8369 21.3026 17.0062 22 16.0353 22H7.96474C6.99379 22 6.1631 21.3026 5.99496 20.3463L4 9", false),
            Path("M21 6L15.375 6M3 6L8.625 6M8.625 6V4C8.625 2.89543 9.52043 2 10.625 2H13.375C14.4796 2 15.375 2.89543 15.375 4V6M8.625 6L15.375 6", false),
        ],
        MoreVert => &[
            Path("M12 12.5C12.2761 12.5 12.5 12.2761 12.5 12C12.5 11.7239 12.2761 11.5 12 11.5C11.7239 11.5 11.5 11.7239 11.5 12C11.5 12.2761 11.7239 12.5 12 12.5Z", true),
            Path("M12 20.5C12.2761 20.5 12.5 20.2761 12.5 20C12.5 19.7239 12.2761 19.5 12 19.5C11.7239 19.5 11.5 19.7239 11.5 20C11.5 20.2761 11.7239 20.5 12 20.5Z", true),
            Path("M12 4.5C12.2761 4.5 12.5 4.27614 12.5 4C12.5 3.72386 12.2761 3.5 12 3.5C11.7239 3.5 11.5 3.72386 11.5 4C11.5 4.27614 11.7239 4.5 12 4.5Z", true),
        ],
        Drag => &[
            Path("M12 12L4 4M4 4V8M4 4H8", false),
            Path("M12 12L20 4M20 4V8M20 4H16", false),
            Path("M12 12L4 20M4 20V16M4 20H8", false),
            Path("M12 12L20 20M20 20V16M20 20H16", false),
        ],
        Folder => &[Path("M2 11V4.6C2 4.26863 2.26863 4 2.6 4H8.77805C8.92127 4 9.05977 4.05124 9.16852 4.14445L12.3315 6.85555C12.4402 6.94876 12.5787 7 12.722 7H21.4C21.7314 7 22 7.26863 22 7.6V11M2 11V19.4C2 19.7314 2.26863 20 2.6 20H21.4C21.7314 20 22 19.7314 22 19.4V11M2 11H22", false)],
        MediaImageFolder => &[
            Path("M22 12.6V20.4C22 20.7314 21.7314 21 21.4 21H13.6C13.2686 21 13 20.7314 13 20.4V12.6C13 12.2686 13.2686 12 13.6 12H21.4C21.7314 12 22 12.2686 22 12.6Z", false),
            Path("M19.5 14.51L19.51 14.4989", false),
            Path("M13 18.2L16.5 17L22 19", false),
            Path("M2 10V3.6C2 3.26863 2.26863 3 2.6 3H8.77805C8.92127 3 9.05977 3.05124 9.16852 3.14445L12.3315 5.85555C12.4402 5.94876 12.5787 6 12.722 6H21.4C21.7314 6 22 6.26863 22 6.6V9M2 10V18.4C2 18.7314 2.26863 19 2.6 19H10M2 10H10", false),
        ],
        MediaVideoFolder => &[
            Path("M22 12.6V20.4C22 20.7314 21.7314 21 21.4 21H13.6C13.2686 21 13 20.7314 13 20.4V12.6C13 12.2686 13.2686 12 13.6 12H21.4C21.7314 12 22 12.2686 22 12.6Z", false),
            Path("M16.918 14.5737C16.5184 14.324 16 14.6113 16 15.0825V17.9175C16 18.3887 16.5184 18.676 16.918 18.4263L19.1859 17.0088C19.5619 16.7738 19.5619 16.2262 19.1859 15.9912L16.918 14.5737Z", false),
            Path("M2 10V3.6C2 3.26863 2.26863 3 2.6 3H8.77805C8.92127 3 9.05977 3.05124 9.16852 3.14445L12.3315 5.85555C12.4402 5.94876 12.5787 6 12.722 6H21.4C21.7314 6 22 6.26863 22 6.6V9M2 10V18.4C2 18.7314 2.26863 19 2.6 19H10M2 10H10", false),
        ],
        MediaVideo => &[
            Path("M21 3.6V20.4C21 20.7314 20.7314 21 20.4 21H3.6C3.26863 21 3 20.7314 3 20.4V3.6C3 3.26863 3.26863 3 3.6 3H20.4C20.7314 3 21 3.26863 21 3.6Z", false),
            Path("M9.89768 8.51296C9.49769 8.28439 9 8.57321 9 9.03391V14.9661C9 15.4268 9.49769 15.7156 9.89768 15.487L15.0883 12.5209C15.4914 12.2906 15.4914 11.7094 15.0883 11.4791L9.89768 8.51296Z", false),
        ],
        Movie => &[
            Path("M7 8.01L7.01 7.99889", false),
            Path("M17 8.01L17.01 7.99889", false),
            Path("M7 12.01L7.01 11.9989", false),
            Path("M17 12.01L17.01 11.9989", false),
            Path("M7 16.01L7.01 15.9989", false),
            Path("M17 16.01L17.01 15.9989", false),
            Path("M7 2H3.6C3.26863 2 3 2.26863 3 2.6V21.4C3 21.7314 3.26863 22 3.6 22H7M7 2V4M7 2H17M17 2H20.4C20.7314 2 21 2.26863 21 2.6V21.4C21 21.7314 20.7314 22 20.4 22H17M17 2V4M17 22V20M17 22H7M7 22V20", false),
        ],
        Camera => &[
            Path("M2 19V9C2 7.89543 2.89543 7 4 7H4.5C5.12951 7 5.72229 6.70361 6.1 6.2L8.32 3.24C8.43331 3.08892 8.61115 3 8.8 3H15.2C15.3889 3 15.5667 3.08892 15.68 3.24L17.9 6.2C18.2777 6.70361 18.8705 7 19.5 7H20C21.1046 7 22 7.89543 22 9V19C22 20.1046 21.1046 21 20 21H4C2.89543 21 2 20.1046 2 19Z", false),
            Path("M12 17C14.2091 17 16 15.2091 16 13C16 10.7909 14.2091 9 12 9C9.79086 9 8 10.7909 8 13C8 15.2091 9.79086 17 12 17Z", false),
        ],
        Screenshot => &[
            Path("M10 21.4V14.3937C10 14.0623 10.2686 13.7937 10.6 13.7937H11.7728C11.9768 13.7937 12.1667 13.6901 12.2772 13.5186L13.7228 11.275C13.8333 11.1036 14.0232 11 14.2272 11H17.7728C17.9768 11 18.1667 11.1036 18.2772 11.275L19.7228 13.5186C19.8333 13.6901 20.0232 13.7937 20.2272 13.7937H21.4C21.7314 13.7937 22 14.0623 22 14.3937V21.4C22 21.7314 21.7314 22 21.4 22H10.6C10.2686 22 10 21.7314 10 21.4Z", false),
            Path("M16 19C17.1046 19 18 18.1046 18 17C18 15.8954 17.1046 15 16 15C14.8954 15 14 15.8954 14 17C14 18.1046 14.8954 19 16 19Z", false),
            Path("M3 18V21H5.5", false),
            Path("M3 9.5L3 14.5", false),
            Path("M3 6V3H6", false),
            Path("M9.5 3L14.5 3", false),
            Path("M18 3H21V5.5", false),
            Path("M21 10V8.5", false),
        ],
        OpenNewWindow => &[
            Path("M21 3L15 3M21 3L12 12M21 3V9", false),
            Path("M21 13V19C21 20.1046 20.1046 21 19 21H5C3.89543 21 3 20.1046 3 19V5C3 3.89543 3.89543 3 5 3H11", false),
        ],
        Check => &[Path("M5 13L9 17L19 7", false)],
        WarningCircle => &[
            Path("M12 7L12 13", false),
            Path("M12 17.01L12.01 16.9989", false),
            Path("M12 22C17.5228 22 22 17.5228 22 12C22 6.47715 17.5228 2 12 2C6.47715 2 2 6.47715 2 12C2 17.5228 6.47715 22 12 22Z", false),
        ],
        KeyCommand => &[
            Path("M9 6V18", false),
            Path("M15 6V18", false),
            Path("M9 6C9 4.34315 7.65685 3 6 3C4.34315 3 3 4.34315 3 6C3 7.65685 4.34315 9 6 9H18C19.6569 9 21 7.65685 21 6C21 4.34315 19.6569 3 18 3C16.3431 3 15 4.34315 15 6", false),
            Path("M9 18C9 19.6569 7.65685 21 6 21C4.34315 21 3 19.6569 3 18C3 16.3431 4.34315 15 6 15H18C19.6569 15 21 16.3431 21 18C21 19.6569 19.6569 21 18 21C16.3431 21 15 19.6569 15 18", false),
        ],
        Settings => &[
            Path("M12 15C13.6569 15 15 13.6569 15 12C15 10.3431 13.6569 9 12 9C10.3431 9 9 10.3431 9 12C9 13.6569 10.3431 15 12 15Z", false),
            Path("M19.6224 10.3954L18.5247 7.7448L20 6L18 4L16.2647 5.48295L13.5578 4.36974L12.9353 2H10.981L10.3491 4.40113L7.70441 5.51596L6 4L4 6L5.45337 7.78885L4.3725 10.4463L2 11V13L4.40111 13.6555L5.51575 16.2997L4 18L6 20L7.79116 18.5403L10.397 19.6123L11 22H13L13.6045 19.6132L16.2551 18.5155C16.6969 18.8313 18 20 18 20L20 18L18.5159 16.2494L19.6139 13.598L21.9999 12.9772L22 11L19.6224 10.3954Z", false),
        ],
        ControlSlider => &[
            Path("M6.75469 17.2828L5.32612 7.28284C5.154 6.07798 6.08892 5 7.30602 5H10.694C11.9111 5 12.846 6.07797 12.6739 7.28284L11.2453 17.2828C11.1046 18.2681 10.2607 19 9.26541 19H8.73459C7.73929 19 6.89545 18.2681 6.75469 17.2828Z", false),
            Path("M2 12L6 12M22 12L12 12", false),
        ],
        Download => &[
            Path("M6 20L18 20", false),
            Path("M12 4V16M12 16L15.5 12.5M12 16L8.5 12.5", false),
        ],
        ShieldCheck => &[
            Path("M8.5 11.5L11.5 14.5L16.5 9.5", false),
            Path("M5 18L3.13036 4.91253C3.05646 4.39524 3.39389 3.91247 3.90398 3.79912L11.5661 2.09641C11.8519 2.03291 12.1481 2.03291 12.4339 2.09641L20.096 3.79912C20.6061 3.91247 20.9435 4.39524 20.8696 4.91252L19 18C18.9293 18.495 18.5 21.5 12 21.5C5.5 21.5 5.07071 18.495 5 18Z", false),
        ],
        NavArrowDown => &[Path("M6 9L12 15L18 9", false)],
        Refresh => &[
            Path("M21.8883 13.5C21.1645 18.3113 17.013 22 12 22C6.47715 22 2 17.5228 2 12C2 6.47715 6.47715 2 12 2C16.1006 2 19.6248 4.46819 21.1679 8", false),
            Path("M17 8H21.4C21.7314 8 22 7.73137 22 7.4V3", false),
        ],
        RefreshDouble => &[
            Path("M21.1679 8C19.6247 4.46819 16.1006 2 11.9999 2C6.81459 2 2.55104 5.94668 2.04932 11", false),
            Path("M17 8H21.4C21.7314 8 22 7.73137 22 7.4V3", false),
            Path("M2.88146 16C4.42458 19.5318 7.94874 22 12.0494 22C17.2347 22 21.4983 18.0533 22 13", false),
            Path("M7.04932 16H2.64932C2.31795 16 2.04932 16.2686 2.04932 16.6V21", false),
        ],
        CloudDownload => &[
            Path("M12 13V22M12 22L15.5 18.5M12 22L8.5 18.5", false),
            Path("M20 17.6073C21.4937 17.0221 23 15.6889 23 13C23 9 19.6667 8 18 8C18 6 18 2 12 2C6 2 6 6 6 8C4.33333 8 1 9 1 13C1 15.6889 2.50628 17.0221 4 17.6073", false),
        ],
    }
}
