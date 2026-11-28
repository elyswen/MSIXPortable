use msix_portatil::workbench::{
    self as wb, Draw, EntryState, Layout, Phase, Queue, SceneInput, Style,
};
use std::collections::HashMap;
mod store_ui;
use msix_portatil::motion::{Tween, FULL};
use msix_portatil::{supported_pe, Arch, Extracted, Info, Prepared, Progress};
use std::{
    cell::RefCell,
    ffi::{c_void, OsString},
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TME_QUERY, TRACKMOUSEEVENT,
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, SystemInformation::*},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::{
                Dialogs::*, DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_FOCUS,
                ODS_HOTLIGHT, ODS_SELECTED,
            },
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
};

const TITLE: &str = "MSIX Portátil";
const OPEN: usize = 101;
const EXTRACT: usize = 102;
const LAUNCH: usize = 103;
const SHORTCUT: usize = 104;
const FOLDER: usize = 105;
const LIST: usize = 106;
const LOCATE: usize = 107;
const WM_INITIAL: u32 = WM_APP + 1;
const TIMER: usize = 1;
const SIZES: (i32, i32) = (1020, 665);
const REASON: usize = 108;
const STORE: usize = 109;
const HELP: usize = 110;
const MOTION: usize = 111;
const HOME: usize = 112;
const QUEUE_LIST: usize = 114;
const REMOVE: usize = 115;
const MOTION_TIMER: usize = 2;
const WM_HOVER: u32 = WM_APP + 2;
const MAKEINTRESOURCE_ICON: *const u16 = 1usize as *const u16;

#[derive(Clone, Copy)]
struct Ui {
    open: HWND,
    extract: HWND,
    launch: HWND,
    shortcut: HWND,
    folder: HWND,
    list: HWND,
    info: HWND,
    status: HWND,
    detail: HWND,
    font: HFONT,
    title_font: HFONT,
    mono_font: HFONT,
    small_font: HFONT,
    heading: HFONT,
    button_font: HFONT,
    reason: HWND,
    store: HWND,
    motion_button: HWND,
    queue_remove: HWND,
    queue_view: HWND,
    help: HWND,
    nav_home: HWND,
    files: HWND,
    rail_brush: HBRUSH,
    bg: HBRUSH,
    panel: HBRUSH,
    well: HBRUSH,
}
struct State {
    ui: Ui,
    root: PathBuf,
    scratch: PathBuf,
    arch: Arch,
    work: Option<Receiver<Done>>,
    prepared: Option<Prepared>,
    extracted: Option<Extracted>,
    initial: Option<PathBuf>,
    stage: Stage,
    error: Option<String>,
    meter: Option<(Arc<Progress>, u64, usize)>,
    pulse: u32,
    percent: u32,
    motion: UiMotion,
    motion_marker: PathBuf,
    store_root: PathBuf,
    winget: PathBuf,
    queue: Queue,
    layout: Layout,
    saved: HashMap<PathBuf, (FileStamp, Extracted)>,
}
enum Done {
    Prepared(Result<Prepared, String>),
    Extracted(Prepared, Result<Extracted, String>),
    Failed(String),
}
thread_local! { static APP: RefCell<Option<State>> = const { RefCell::new(None) }; }

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn wp(s: &Path) -> Vec<u16> {
    s.as_os_str().encode_wide().chain([0]).collect()
}
fn err(e: io::Error) -> String {
    e.to_string()
}
fn io_last() -> String {
    io::Error::last_os_error().to_string()
}
unsafe fn label(hwnd: HWND, s: &str) {
    SetWindowTextW(hwnd, w(s).as_ptr());
}
unsafe fn toggle(hwnd: HWND, enabled: bool) {
    enable_window(hwnd, enabled as i32);
    InvalidateRect(hwnd, null(), 1);
}
#[link(name = "user32")]
extern "system" {
    #[link_name = "EnableWindow"]
    fn enable_window(window: HWND, enabled: i32) -> i32;
    fn SetFocus(window: HWND) -> HWND;
    fn GetKeyState(key: i32) -> i16;
}
unsafe fn msg(hwnd: HWND, text: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    MessageBoxW(hwnd, w(text).as_ptr(), w(TITLE).as_ptr(), flags)
}
unsafe fn native_arch() -> Result<Arch, String> {
    let mut si: SYSTEM_INFO = std::mem::zeroed();
    GetNativeSystemInfo(&mut si);
    match si.Anonymous.Anonymous.wProcessorArchitecture {
        9 => Ok(Arch::X64),
        0 => Ok(Arch::X86),
        12 => Err("Este ZIP foi preparado para Windows x64 (Intel/AMD), não para ARM64.".into()),
        _ => Err("Arquitetura do Windows não suportada.".into()),
    }
}
unsafe fn known_folder(id: &GUID) -> Result<PathBuf, String> {
    let mut ptr = null_mut();
    let hr = SHGetKnownFolderPath(id, 0, null_mut(), &mut ptr);
    if hr < 0 || ptr.is_null() {
        return Err(format!("Pasta do Windows não encontrada (0x{hr:08X})."));
    }
    let mut len = 0;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    let path = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(ptr, len)));
    CoTaskMemFree(ptr.cast());
    Ok(path)
}
const LOCAL: GUID = GUID::from_u128(0xf1b32785_6fba_4fcf_9d55_7b8e7f157091);
const DESKTOP: GUID = GUID::from_u128(0xb4bfcc3a_db2c_424c_b029_7fe99a87c641);

fn real_dir(p: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    match fs::create_dir(p) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(err(e)),
    }
    let meta = fs::symlink_metadata(p).map_err(err)?;
    if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
        return Err("A pasta de dados não pode ser um link ou ponto de redirecionamento.".into());
    }
    Ok(())
}
unsafe fn child(
    parent: HWND,
    kind: &str,
    title: &str,
    flags: u32,
    rect: (i32, i32, i32, i32),
    id: usize,
    font: HFONT,
) -> HWND {
    let h = CreateWindowExW(
        0,
        w(kind).as_ptr(),
        w(title).as_ptr(),
        WS_VISIBLE | WS_CHILD | flags,
        rect.0,
        rect.1,
        rect.2,
        rect.3,
        parent,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    if !h.is_null() {
        SendMessageW(h, WM_SETFONT, font as usize, 1);
    }
    h
}
unsafe fn font(height: i32, weight: i32) -> HFONT {
    CreateFontW(
        -height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w("Segoe UI").as_ptr(),
    )
}
const BG: u32 = gray(wb::BLACK as u32);
const PANEL: u32 = gray(wb::PANEL as u32);
const WELL: u32 = gray(wb::WELL as u32);
const STROKE: u32 = gray(wb::LINE as u32);
const TXT: u32 = gray(245);
const MUTE: u32 = gray(182);
const ACCENT: u32 = gray(245);
const SELECTED: u32 = gray(51);
const DISABLED: u32 = gray(132);
const ERROR_INK: u32 = gray(229);

const fn gray(level: u32) -> u32 {
    level * 0x010101
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Empty,
    Inspecting,
    Prepared,
    Extracting,
    Complete,
    Error,
}

#[derive(Clone, Copy)]
struct Theme {
    contrast: bool,
}
impl Theme {
    unsafe fn read() -> Self {
        let mut hc: HIGHCONTRASTW = std::mem::zeroed();
        hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        let contrast = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0
            && hc.dwFlags & HCF_HIGHCONTRASTON != 0;
        Self { contrast }
    }
    unsafe fn get(self, style: u32, sys: SYS_COLOR_INDEX) -> u32 {
        if self.contrast {
            GetSysColor(sys)
        } else {
            style
        }
    }
}

unsafe fn fill(dc: HDC, r: &RECT, color: u32) {
    let b = CreateSolidBrush(color);
    if !b.is_null() {
        FillRect(dc, r, b);
        DeleteObject(b);
    }
}
unsafe fn box_bg(dc: HDC, r: RECT, bg: u32, border: u32, radius: i32) {
    let b = CreateSolidBrush(bg);
    let p = CreatePen(PS_SOLID, 1, border);
    if b.is_null() || p.is_null() {
        if !b.is_null() {
            DeleteObject(b);
        }
        if !p.is_null() {
            DeleteObject(p);
        }
        return;
    }
    let ob = SelectObject(dc, b);
    let op = SelectObject(dc, p);
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(dc, op);
    SelectObject(dc, ob);
    DeleteObject(p);
    DeleteObject(b);
}
unsafe fn ink(dc: HDC, f: HFONT, s: &str, mut r: RECT, color: u32, flags: u32) {
    let a = w(s);
    let old = SelectObject(dc, f);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, color);
    DrawTextW(
        dc,
        a.as_ptr(),
        (a.len() - 1) as i32,
        &mut r,
        flags | DT_NOPREFIX,
    );
    SelectObject(dc, old);
}
unsafe fn stroke(dc: HDC, points: &[(i32, i32)], color: u32, width: i32) {
    let p = CreatePen(PS_SOLID, width, color);
    if p.is_null() {
        return;
    }
    let old = SelectObject(dc, p);
    let line: Vec<POINT> = points.iter().map(|&(x, y)| POINT { x, y }).collect();
    Polyline(dc, line.as_ptr(), line.len() as i32);
    SelectObject(dc, old);
    DeleteObject(p);
}
struct UiMotion {
    disabled: bool,
    start: u64,
    hover: [Tween; 15],
    progress: Tween,
}
impl UiMotion {
    unsafe fn new(disabled: bool) -> Self {
        Self {
            disabled,
            start: now(),
            hover: [Tween::default(); 15],
            progress: Tween::default(),
        }
    }
}
fn now() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}
unsafe fn os_motion() -> bool {
    let mut value = 1i32;
    SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        (&mut value as *mut i32).cast(),
        0,
    ) != 0
        && value != 0
}
unsafe fn motion_on(s: &State) -> bool {
    !s.motion.disabled && os_motion() && !Theme::read().contrast
}
unsafe extern "system" fn watch_button(
    window: HWND,
    m: u32,
    key: WPARAM,
    value: LPARAM,
    id: usize,
    owner: usize,
) -> LRESULT {
    let host = owner as HWND;
    match m {
        WM_MOUSEMOVE => {
            let mut hover = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_QUERY,
                hwndTrack: window,
                dwHoverTime: 0,
            };
            if TrackMouseEvent(&mut hover) == 0 || hover.dwFlags & TME_LEAVE == 0 {
                hover.dwFlags = TME_LEAVE;
                hover.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
                hover.hwndTrack = window;
                TrackMouseEvent(&mut hover);
                PostMessageW(host, WM_HOVER, id, 1);
            }
        }
        windows_sys::Win32::UI::Controls::WM_MOUSELEAVE => {
            PostMessageW(host, WM_HOVER, id, 0);
        }
        WM_ENABLE if key == 0 => {
            PostMessageW(host, WM_HOVER, id, 0);
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(window, Some(watch_button), id);
        }
        _ => {}
    }
    DefSubclassProc(window, m, key, value)
}
fn mix(a: u32, b: u32, t: u16) -> u32 {
    let a = a & 255;
    let b = b & 255;
    gray((a * (u32::from(FULL) - u32::from(t)) + b * u32::from(t)) / u32::from(FULL))
}
unsafe fn frames(s: &mut State, hwnd: HWND) {
    let time = now();
    if !motion_on(s) {
        for t in &mut s.motion.hover {
            t.finish();
        }
        s.motion.progress.finish();
    }
    for id in [
        OPEN, EXTRACT, LAUNCH, SHORTCUT, FOLDER, LOCATE, REASON, STORE, HELP, MOTION, HOME, REMOVE,
    ] {
        let h = GetDlgItem(hwnd, id as i32);
        if !h.is_null() && IsWindowVisible(h) != 0 {
            InvalidateRect(h, null(), 0);
        }
    }
    if time.saturating_sub(s.motion.start) < 350 && s.stage == Stage::Empty {
        InvalidateRect(hwnd, &native_rect(s.layout.hero), 0);
    }
    InvalidateRect(hwnd, &native_rect(s.layout.bar), 0);
    if !motion_on(s)
        || (!s.motion.progress.active(time)
            && !s.motion.hover.iter().any(|t| t.active(time))
            && (s.stage != Stage::Empty || time.saturating_sub(s.motion.start) > 350))
    {
        KillTimer(hwnd, MOTION_TIMER);
    }
}
unsafe fn guide(hwnd: HWND) {
    msg(hwnd,"1. Abra um pacote local ou use Loja Microsoft.\r\n2. Confira o arquivo e os aplicativos que ele declara.\r\n3. Extraia para uma pasta nova; depois escolha se quer abrir um aplicativo ou criar um atalho.\r\n\r\nCtrl+O: pacote local · Ctrl+L: Loja · Ctrl+M: movimento\r\n\r\nA extração não conserta a Microsoft Store nem instala licenças ou dependências. Use pacotes de origem confiável.",MB_ICONINFORMATION);
}
unsafe fn switch_motion(s: &mut State, hwnd: HWND) {
    if !os_motion() || Theme::read().contrast {
        msg(hwnd,"O Windows tem animações desativadas ou usa alto contraste. Este app respeita essa preferência.",MB_ICONINFORMATION);
        return;
    }
    let marker = &s.motion_marker;
    let changed = if s.motion.disabled {
        match fs::remove_file(marker) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            v => v,
        }
    } else {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(marker)
            .map(|_| ())
    };
    if let Err(e) = changed {
        msg(
            hwnd,
            &format!("A preferência não pôde ser salva: {e}"),
            MB_ICONERROR,
        );
        return;
    }
    s.motion.disabled = !s.motion.disabled;
    if s.motion.disabled {
        frames(s, hwnd);
    }
    update(s);
}

fn native_rect(r: wb::Rect) -> RECT {
    rect(r.x, r.y, r.w, r.h)
}
fn native_area(r: wb::Rect) -> (i32, i32, i32, i32) {
    (r.x, r.y, r.w, r.h)
}
fn view_phase(stage: Stage) -> Phase {
    match stage {
        Stage::Empty => Phase::Welcome,
        Stage::Inspecting => Phase::Inspect,
        Stage::Prepared => Phase::Ready,
        Stage::Extracting => Phase::Extract,
        Stage::Complete => Phase::Complete,
        Stage::Error => Phase::Error,
    }
}
unsafe fn paint(hwnd: HWND, s: Option<&State>) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    if dc.is_null() {
        return;
    }
    if let Some(s) = s {
        let th = Theme::read();
        let active = motion_on(s);
        let ms = now().saturating_sub(s.motion.start).min(300);
        let shift = if active && s.stage == Stage::Empty {
            (12 * ((300 - ms) * (300 - ms)) / 90000) as i32
        } else {
            0
        };
        let progress = if active {
            s.motion.progress.value(now())
        } else {
            ((s.percent * u32::from(FULL)) / 100) as u16
        };
        let pulse = if active {
            let tick = s.pulse % 80;
            ((if tick <= 40 { tick } else { 80 - tick }) * 1024 / 40) as u16
        } else {
            0
        };
        let no_apps = SendMessageW(s.ui.list, LB_GETCOUNT, 0, 0) <= 0;
        for draw in wb::scene(
            &s.layout,
            SceneInput {
                phase: view_phase(s.stage),
                count: s.queue.entries.len(),
                no_apps,
                progress,
                pulse,
                shift,
            },
        ) {
            match draw {
                Draw::Box(r, border_fill, border, radius) if r.w > 0 && r.h > 0 => {
                    let color = th.get(
                        gray(border_fill as u32),
                        if border_fill == wb::WHITE {
                            COLOR_HIGHLIGHT
                        } else {
                            COLOR_WINDOW
                        },
                    );
                    let border = th.get(gray(border as u32), COLOR_WINDOWTEXT);
                    if radius == 0 {
                        fill(dc, &native_rect(r), color);
                    } else {
                        box_bg(dc, native_rect(r), color, border, radius);
                    }
                }
                Draw::Text(r, text, level, style) => {
                    let f = match style {
                        Style::Title => s.ui.title_font,
                        Style::Brand => s.ui.heading,
                        Style::Strong => s.ui.button_font,
                        Style::Body => s.ui.font,
                        Style::Small => s.ui.small_font,
                        Style::Mono => s.ui.mono_font,
                    };
                    ink(
                        dc,
                        f,
                        &text,
                        native_rect(r),
                        th.get(gray(level as u32), COLOR_WINDOWTEXT),
                        DT_SINGLELINE | DT_LEFT | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                }
                Draw::Stroke(points, level, width) => stroke(
                    dc,
                    &points,
                    th.get(gray(level as u32), COLOR_WINDOWTEXT),
                    width,
                ),
                _ => {}
            }
        }
    }
    EndPaint(hwnd, &ps);
}
unsafe fn reposition(hwnd: HWND, s: &mut State) {
    let mut bounds: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut bounds);
    s.layout = Layout::new(bounds.right, bounds.bottom);
    let l = s.layout;
    for (c, p) in [
        (s.ui.open, l.open),
        (s.ui.store, l.nav_store),
        (s.ui.motion_button, l.motion),
        (s.ui.nav_home, l.nav_home),
        (s.ui.files, l.nav_files),
        (s.ui.queue_view, l.queue.inside(2)),
        (s.ui.queue_remove, l.queue_remove),
        (s.ui.help, l.help),
        (s.ui.info, l.info),
        (s.ui.list, l.apps.inside(2)),
        (s.ui.detail, l.detail),
        (s.ui.launch, l.launch),
        (s.ui.extract, l.extract),
        (s.ui.shortcut, l.shortcut),
        (s.ui.folder, l.folder),
        (s.ui.reason, l.error),
    ] {
        MoveWindow(c, p.x, p.y, p.w, p.h, 0);
    }
    let p = l.status;
    MoveWindow(
        s.ui.status,
        p.x,
        p.y,
        if s.error.is_some() { p.w } else { l.hero.w },
        p.h,
        0,
    );
    RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
}
unsafe fn paint_control(s: &State, item: &DRAWITEMSTRUCT) {
    let th = Theme::read();
    let bg = th.get(BG, COLOR_WINDOW);
    let base = th.get(PANEL, COLOR_WINDOW);
    let accent = th.get(ACCENT, COLOR_HIGHLIGHT);
    let line = th.get(STROKE, COLOR_WINDOWTEXT);
    let white = th.get(TXT, COLOR_WINDOWTEXT);
    let focus = item.itemState & ODS_FOCUS != 0;
    if matches!(item.CtlID as usize, LIST | QUEUE_LIST) {
        let selected = item.itemState & ODS_SELECTED != 0;
        fill(
            item.hDC,
            &item.rcItem,
            if selected {
                th.get(SELECTED, COLOR_HIGHLIGHT)
            } else {
                th.get(WELL, COLOR_WINDOW)
            },
        );
        if item.itemID == u32::MAX {
            return;
        }
        let len = SendMessageW(item.hwndItem, LB_GETTEXTLEN, item.itemID as usize, 0);
        if !(0..=600).contains(&len) {
            return;
        }
        let mut text = vec![0u16; len as usize + 1];
        SendMessageW(
            item.hwndItem,
            LB_GETTEXT,
            item.itemID as usize,
            text.as_mut_ptr() as isize,
        );
        let mut r = item.rcItem;
        r.left += 9;
        r.right -= 7;
        let shown = String::from_utf16_lossy(&text[..len as usize]);
        let row_color = if selected {
            th.get(ACCENT, COLOR_HIGHLIGHTTEXT)
        } else {
            white
        };
        if item.CtlID as usize == QUEUE_LIST {
            if let Some((state, name)) = shown.split_once(" · ") {
                let mut top = r;
                top.bottom = top.top + 25;
                let mut bottom = r;
                bottom.top = top.bottom - 2;
                ink(
                    item.hDC,
                    s.ui.small_font,
                    name,
                    top,
                    row_color,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                ink(
                    item.hDC,
                    s.ui.mono_font,
                    state,
                    bottom,
                    if selected {
                        row_color
                    } else {
                        th.get(MUTE, COLOR_WINDOWTEXT)
                    },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
        } else {
            ink(
                item.hDC,
                s.ui.small_font,
                &shown,
                r,
                row_color,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
        if focus {
            DrawFocusRect(item.hDC, &item.rcItem);
        }
        return;
    }
    let id = item.CtlID as usize;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let focused = item.itemState & (ODS_FOCUS | ODS_HOTLIGHT) != 0;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let hero = match s.stage {
        Stage::Empty | Stage::Inspecting => id == OPEN,
        Stage::Prepared | Stage::Extracting => id == EXTRACT,
        Stage::Complete => {
            if s.extracted.as_ref().is_some_and(|o| {
                selection(s)
                    .and_then(|i| o.apps.get(i))
                    .is_some_and(Option::is_some)
            }) {
                id == LAUNCH
            } else {
                id == FOLDER
            }
        }
        Stage::Error => {
            if s.prepared.is_some() {
                id == EXTRACT
            } else {
                id == OPEN
            }
        }
    } && !disabled;
    let nav = matches!(id, HOME | STORE | LOCATE | MOTION | REMOVE);
    let container = if nav {
        th.get(gray(wb::RAIL as u32), COLOR_WINDOW)
    } else if id == OPEN {
        th.get(gray(29), COLOR_WINDOW)
    } else {
        bg
    };
    fill(item.hDC, &item.rcItem, container);
    let hover = if disabled {
        0
    } else {
        s.motion
            .hover
            .get(id.saturating_sub(OPEN))
            .map(|v| v.value(now()))
            .unwrap_or(0)
    };
    let color = if hero {
        if pressed {
            th.get(gray(206), COLOR_HIGHLIGHT)
        } else if th.contrast {
            accent
        } else {
            mix(accent, gray(218), hover)
        }
    } else if pressed {
        th.get(SELECTED, COLOR_WINDOW)
    } else if th.contrast {
        base
    } else if id == HOME {
        mix(gray(50), gray(62), hover)
    } else if nav {
        mix(container, gray(43), hover)
    } else {
        mix(base, gray(43), hover)
    };
    let mut bounds = item.rcItem;
    bounds.left += 1;
    bounds.top += 1;
    bounds.right -= 1;
    bounds.bottom -= 1;
    if pressed && motion_on(s) {
        bounds.top += 1;
        bounds.bottom += 1;
    }
    box_bg(
        item.hDC,
        bounds,
        color,
        if hero || focused {
            accent
        } else if th.contrast {
            line
        } else {
            mix(line, gray(142), hover)
        },
        10,
    );
    if focus {
        let mut ring = bounds;
        ring.left += 4;
        ring.top += 4;
        ring.right -= 4;
        ring.bottom -= 4;
        DrawFocusRect(item.hDC, &ring);
    }
    let mut name = [0u16; 128];
    let n = GetWindowTextW(item.hwndItem, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
    let ink_color = if disabled {
        th.get(DISABLED, COLOR_GRAYTEXT)
    } else if hero {
        th.get(BG, COLOR_HIGHLIGHTTEXT)
    } else {
        white
    };
    if nav {
        bounds.left += 12;
        bounds.right -= 8;
    }
    ink(
        item.hDC,
        s.ui.button_font,
        &String::from_utf16_lossy(&name[..n]),
        bounds,
        ink_color,
        (if nav { DT_LEFT } else { DT_CENTER }) | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
}

unsafe fn layout(hwnd: HWND) -> Option<Ui> {
    let font = font(16, 400);
    let title_font = self::font(34, 700);
    let mono_font = self::font(12, 650);
    let small_font = self::font(14, 400);
    let heading = self::font(19, 650);
    let button_font = self::font(15, 600);
    let l = Layout::new(SIZES.0, SIZES.1);
    let button = |name, area, id| {
        child(
            hwnd,
            "BUTTON",
            name,
            WS_TABSTOP | BS_OWNERDRAW as u32,
            native_area(area),
            id,
            button_font,
        )
    };
    let open = button("Adicionar pacotes…", l.open, OPEN);
    let nav_home = button("Área de trabalho", l.nav_home, HOME);
    let store = button("Loja Microsoft", l.nav_store, STORE);
    let files = button("Meus arquivos", l.nav_files, LOCATE);
    let help = button("Guia · F1", l.help, HELP);
    let motion_button = button("Movimento: ligado", l.motion, MOTION);
    let info = child(
        hwnd,
        "EDIT",
        "Adicione um pacote para ver os detalhes.\r\nNenhuma instalação é feita nesta etapa.",
        WS_TABSTOP | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32 | WS_VSCROLL,
        native_area(l.info),
        210,
        font,
    );
    let listbox = |area, id| {
        child(
            hwnd,
            "LISTBOX",
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | LBS_NOTIFY as u32
                | LBS_HASSTRINGS as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_NOINTEGRALHEIGHT as u32,
            native_area(area),
            id,
            small_font,
        )
    };
    let queue_view = listbox(l.queue.inside(2), QUEUE_LIST);
    let queue_remove = button("Remover da fila", l.queue_remove, REMOVE);
    let list = listbox(l.apps.inside(2), LIST);
    SendMessageW(list, LB_SETITEMHEIGHT, 0, 27);
    SendMessageW(queue_view, LB_SETITEMHEIGHT, 0, 44);
    let detail = child(
        hwnd,
        "STATIC",
        "",
        0,
        native_area(l.detail),
        211,
        small_font,
    );
    let extract = button("Extrair em nova pasta", l.extract, EXTRACT);
    let launch = button("Abrir aplicativo…", l.launch, LAUNCH);
    let shortcut = button("Criar atalho…", l.shortcut, SHORTCUT);
    let folder = button("Abrir pasta", l.folder, FOLDER);
    let reason = button("Detalhes do erro", l.error, REASON);
    let status = child(
        hwnd,
        "STATIC",
        "Use pacotes locais ou a Loja Microsoft.",
        0,
        native_area(l.status),
        212,
        small_font,
    );
    for c in [
        reason,
        extract,
        launch,
        shortcut,
        folder,
        list,
        queue_view,
        queue_remove,
    ] {
        ShowWindow(c, SW_HIDE);
    }
    if [
        open,
        nav_home,
        store,
        files,
        help,
        motion_button,
        info,
        list,
        queue_view,
        queue_remove,
        detail,
        extract,
        launch,
        shortcut,
        folder,
        reason,
        status,
    ]
    .iter()
    .any(|x| x.is_null())
    {
        return None;
    }
    for (control, id) in [
        (open, OPEN),
        (nav_home, HOME),
        (files, LOCATE),
        (extract, EXTRACT),
        (launch, LAUNCH),
        (shortcut, SHORTCUT),
        (folder, FOLDER),
        (reason, REASON),
        (store, STORE),
        (help, HELP),
        (motion_button, MOTION),
        (queue_remove, REMOVE),
    ] {
        SetWindowSubclass(control, Some(watch_button), id, hwnd as usize);
    }
    Some(Ui {
        open,
        nav_home,
        store,
        files,
        help,
        motion_button,
        info,
        list,
        queue_view,
        queue_remove,
        detail,
        extract,
        launch,
        shortcut,
        folder,
        reason,
        status,
        font,
        title_font,
        small_font,
        mono_font,
        heading,
        button_font,
        bg: CreateSolidBrush(BG),
        panel: CreateSolidBrush(PANEL),
        well: CreateSolidBrush(WELL),
        rail_brush: CreateSolidBrush(gray(wb::RAIL as u32)),
    })
}
unsafe fn choose(hwnd: HWND) -> Option<Vec<PathBuf>> {
    let mut buf = vec![0u16; 32768];
    let filter = w("Pacotes Windows (*.msix;*.appx;*.msixbundle;*.appxbundle)\0*.msix;*.appx;*.msixbundle;*.appxbundle\0");
    let title = w("Escolha um pacote de origem confiável");
    let mut config: OPENFILENAMEW = std::mem::zeroed();
    config.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    config.hwndOwner = hwnd;
    config.lpstrFilter = filter.as_ptr();
    config.lpstrFile = buf.as_mut_ptr();
    config.nMaxFile = buf.len() as u32;
    config.lpstrTitle = title.as_ptr();
    config.Flags = OFN_PATHMUSTEXIST
        | OFN_FILEMUSTEXIST
        | OFN_NOCHANGEDIR
        | OFN_EXPLORER
        | OFN_ALLOWMULTISELECT;
    if GetOpenFileNameW(&mut config) == 0 {
        let c = CommDlgExtendedError();
        if c != 0 {
            msg(
                hwnd,
                &format!("O seletor do Windows não abriu. Código 0x{c:X}."),
                MB_ICONERROR,
            );
        }
        return None;
    }
    let mut names = buf
        .split(|c| *c == 0)
        .take_while(|w| !w.is_empty())
        .take(wb::MAX_QUEUE + 1);
    let first = PathBuf::from(OsString::from_wide(names.next()?));
    let rest = names
        .map(|n| first.join(OsString::from_wide(n)))
        .collect::<Vec<_>>();
    Some(if rest.is_empty() { vec![first] } else { rest })
}
unsafe fn selection(s: &State) -> Option<usize> {
    let at = SendMessageW(s.ui.list, LB_GETCURSEL, 0, 0);
    (at >= 0).then_some(at as usize)
}
type FileStamp = (u64, std::time::SystemTime);
fn file_stamp(p: &Path) -> Option<FileStamp> {
    let m = p.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}
unsafe fn refresh_queue(s: &State) {
    let view = s.ui.queue_view;
    let top = SendMessageW(view, LB_GETTOPINDEX, 0, 0).max(0) as usize;
    SendMessageW(view, WM_SETREDRAW, 0, 0);
    SendMessageW(view, LB_RESETCONTENT, 0, 0);
    for e in &s.queue.entries {
        let name = e.path.file_name().unwrap_or_default().to_string_lossy();
        let short = name.chars().take(37).collect::<String>();
        let line = w(&format!("{} · {short}", e.state.label()));
        SendMessageW(view, LB_ADDSTRING, 0, line.as_ptr() as isize);
    }
    if let Some(i) = s.queue.selected {
        SendMessageW(view, LB_SETCURSEL, i, 0);
    }
    if top < s.queue.entries.len() && s.queue.selected.is_none() {
        SendMessageW(view, LB_SETTOPINDEX, top, 0);
    }
    SendMessageW(view, WM_SETREDRAW, 1, 0);
    ShowWindow(
        view,
        if s.queue.entries.is_empty() {
            SW_HIDE
        } else {
            SW_SHOWNA
        },
    );
    ShowWindow(
        s.ui.queue_remove,
        if s.queue.selected.is_none() {
            SW_HIDE
        } else {
            SW_SHOWNA
        },
    );
    toggle(view, s.work.is_none());
    toggle(s.ui.queue_remove, s.work.is_none());
}
unsafe fn activate(hwnd: HWND, s: &mut State, index: usize) {
    if s.work.is_some() || !s.queue.select(index) {
        return;
    }
    if let Some(item) = s.queue.current() {
        start(hwnd, s, item.path.clone());
    }
}
unsafe fn add_paths(hwnd: HWND, s: &mut State, paths: Vec<PathBuf>) {
    if s.work.is_some() {
        return;
    }
    let mut first = None;
    let mut limited = false;
    for path in paths {
        if !local_file(&path) || !wb::is_package(&path) {
            continue;
        }
        if let Some(i) = s.queue.insert(path) {
            first.get_or_insert(i);
        } else {
            limited = true;
        }
    }
    if let Some(i) = first {
        activate(hwnd, s, i);
        if limited {
            msg(
                hwnd,
                "A fila aceita 32 pacotes por sessão. Remover itens da fila não apaga arquivos.",
                MB_ICONINFORMATION,
            );
        }
    } else {
        label(
            s.ui.status,
            if limited {
                "A fila tem 32 pacotes. Remova um item para abrir espaço."
            } else {
                "Nenhum MSIX, APPX ou bundle local foi encontrado."
            },
        );
        update(s);
    }
}
unsafe fn remove_current(hwnd: HWND, s: &mut State) {
    if s.work.is_some() {
        return;
    }
    let Some(i) = s.queue.selected else {
        return;
    };
    if let Some(e) = s.queue.remove(i) {
        s.saved.remove(&e.path);
    }
    s.prepared = None;
    s.extracted = None;
    s.error = None;
    if !s.queue.entries.is_empty() {
        activate(hwnd, s, i.min(s.queue.entries.len() - 1));
    } else {
        s.stage = Stage::Empty;
        s.motion.start = now();
        s.percent = 0;
        s.motion.progress.target(0, now(), 0);
        SendMessageW(s.ui.list, LB_RESETCONTENT, 0, 0);
        label(
            s.ui.info,
            "Adicione um pacote para ver os detalhes.\r\nNenhuma instalação é feita nesta etapa.",
        );
        label(s.ui.status, "Removido da fila. Nenhum arquivo foi apagado.");
        update(s);
        SetFocus(s.ui.open);
    }
}
unsafe fn update(s: &State) {
    let idle = s.work.is_none();
    toggle(s.ui.open, idle);
    toggle(s.ui.store, idle);
    label(
        s.ui.motion_button,
        if !os_motion() || Theme::read().contrast {
            "Movimento: sistema"
        } else if s.motion.disabled {
            "Movimento: reduzido"
        } else {
            "Movimento: ligado"
        },
    );
    for ctl in [s.ui.info, s.ui.detail] {
        ShowWindow(
            ctl,
            if s.stage == Stage::Empty {
                SW_HIDE
            } else {
                SW_SHOWNA
            },
        );
    }
    let list_has_entries = SendMessageW(s.ui.list, LB_GETCOUNT, 0, 0) > 0;
    ShowWindow(
        s.ui.list,
        if list_has_entries { SW_SHOWNA } else { SW_HIDE },
    );
    toggle(s.ui.list, idle && list_has_entries);
    toggle(
        s.ui.extract,
        idle && s.prepared.is_some() && s.extracted.is_none(),
    );
    toggle(s.ui.folder, idle && s.extracted.is_some());
    let i = selection(s);
    let app = i.and_then(|i| s.prepared.as_ref()?.info.apps.get(i));
    let extracted = i.and_then(|i| s.extracted.as_ref()?.apps.get(i)?.as_deref());
    toggle(s.ui.launch, idle && extracted.is_some());
    toggle(s.ui.shortcut, idle && extracted.is_some());
    let issue = i.and_then(|i| s.extracted.as_ref()?.problems.get(i)?.as_deref());
    let detail = if let Some(app) = app {
        if let Some(issue) = issue.or(app.why.as_deref()) {
            issue.to_string()
        } else if extracted.is_some() {
            format!("Possível modo portátil: {}", app.executable)
        } else {
            format!(
                "Executável declarado: {}. Extraia antes de abrir.",
                app.executable
            )
        }
    } else if s.prepared.is_some() {
        "Nenhum aplicativo declarado. Só é possível extrair arquivos.".into()
    } else {
        "Só conteúdo de fonte confiável. A assinatura do pacote não é verificada aqui.".into()
    };
    label(s.ui.detail, &detail);
    ShowWindow(
        s.ui.reason,
        if s.error.is_some() {
            SW_SHOWNA
        } else {
            SW_HIDE
        },
    );
    let p = s.layout.status;
    MoveWindow(
        s.ui.status,
        p.x,
        p.y,
        if s.error.is_some() {
            p.w
        } else {
            s.layout.hero.w
        },
        p.h,
        0,
    );
    ShowWindow(
        s.ui.extract,
        if s.prepared.is_some() && s.extracted.is_none() {
            SW_SHOWNA
        } else {
            SW_HIDE
        },
    );
    for btn in [s.ui.launch, s.ui.shortcut] {
        ShowWindow(
            btn,
            if extracted.is_some() {
                SW_SHOWNA
            } else {
                SW_HIDE
            },
        );
    }
    ShowWindow(
        s.ui.folder,
        if s.extracted.is_some() {
            SW_SHOWNA
        } else {
            SW_HIDE
        },
    );
    refresh_queue(s);
    RedrawWindow(
        GetParent(s.ui.open),
        null(),
        null_mut(),
        RDW_INVALIDATE | RDW_ALLCHILDREN,
    );
}
unsafe fn show_info(s: &State, info: &Info) {
    let deps = if info.dependencies.is_empty() {
        "Nenhuma dependência declarada; compatibilidade não garantida.".into()
    } else {
        format!(
            "Dependências declaradas (não serão instaladas): {}",
            info.dependencies.join(", ")
        )
    };
    let resources = if info.skipped_resources > 0 {
        format!(
            " | {} pacote(s) de recursos não extraídos",
            info.skipped_resources
        )
    } else {
        String::new()
    };
    let txt = format!(
        "{}\r\n{}\r\nv{}  ·  {}  ·  {:.1} MiB{}\r\nEditor declarado: {} (não verificado)\r\n{}",
        info.source,
        info.name,
        info.version,
        info.arch,
        info.expanded as f64 / 1048576.0,
        resources,
        info.publisher,
        deps
    );
    label(s.ui.info, &txt);
    SendMessageW(s.ui.list, LB_RESETCONTENT, 0, 0);
    for a in &info.apps {
        let line = w(&format!(
            "{}{}",
            a.name,
            if a.why.is_some() {
                "  ·  somente extração"
            } else {
                ""
            }
        ));
        SendMessageW(s.ui.list, LB_ADDSTRING, 0, line.as_ptr() as isize);
    }
    if !info.apps.is_empty() {
        let first = info.apps.iter().position(|x| x.why.is_none()).unwrap_or(0);
        SendMessageW(s.ui.list, LB_SETCURSEL, first, 0);
    }
}
fn local_file(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        && path.is_absolute()
}
unsafe fn failed(s: &mut State, summary: &str, details: String) {
    s.stage = Stage::Error;
    s.queue.state(EntryState::Error);
    s.meter = None;
    s.error = Some(details);
    label(s.ui.status, summary);
    update(s);
}
unsafe fn start(hwnd: HWND, s: &mut State, path: PathBuf) {
    if s.work.is_some() {
        return;
    }
    if !local_file(&path) {
        s.error=Some("Escolha um arquivo com caminho completo em um disco do Windows. Caminhos de rede UNC não são aceitos.".into());
        label(
            s.ui.status,
            "Selecione um pacote em um disco do computador.",
        );
        update(s);
        return;
    }
    let (tx, rx) = mpsc::channel();
    let dir = s.scratch.clone();
    let arch = s.arch;
    if SetTimer(hwnd, TIMER, 78, None) == 0 {
        s.error = Some(io_last());
        label(s.ui.status, "Não deu para iniciar a inspeção.");
        update(s);
        return;
    }
    let spawned = thread::Builder::new().spawn(move || {
        let _ = tx.send(Done::Prepared(msix_portatil::prepare(&path, &dir, arch)));
    });
    if let Err(e) = spawned {
        KillTimer(hwnd, TIMER);
        s.error = Some(e.to_string());
        label(s.ui.status, "Não deu para iniciar a inspeção.");
        update(s);
        return;
    }
    s.work = Some(rx);
    s.prepared = None;
    s.extracted = None;
    s.error = None;
    s.meter = None;
    s.stage = Stage::Inspecting;
    s.queue.state(EntryState::Inspecting);
    s.pulse = 0;
    SendMessageW(s.ui.list, LB_RESETCONTENT, 0, 0);
    label(s.ui.info, "Lendo a estrutura e o manifesto do pacote…");
    label(
        s.ui.status,
        "Inspecionando pacote. Nenhum aplicativo será executado.",
    );
    update(s);
}
unsafe fn extract(hwnd: HWND, s: &mut State) {
    if s.work.is_some() || s.extracted.is_some() || s.prepared.is_none() {
        return;
    }
    if SetTimer(hwnd, TIMER, 78, None) == 0 {
        failed(s, "Não deu para iniciar a extração.", io_last());
        return;
    }
    let Some(mut p) = s.prepared.take() else {
        return;
    };
    let (tx, rx) = mpsc::channel();
    let root = s.root.clone();
    let arch = s.arch;
    let meter = Arc::new(Progress::default());
    let counter = Arc::clone(&meter);
    let items = p.entry_count();
    let bytes = p.info.expanded;
    let spawned = thread::Builder::new().spawn(move || {
        let out = p.extract_metered(&root, arch, &counter);
        let _ = tx.send(Done::Extracted(p, out));
    });
    if let Err(e) = spawned {
        KillTimer(hwnd, TIMER);
        ShowWindow(s.ui.list, SW_HIDE);
        SendMessageW(s.ui.list, LB_RESETCONTENT, 0, 0);
        label(s.ui.info, "Selecione o pacote novamente.");
        failed(s, "Não deu para iniciar a extração.", e.to_string());
        return;
    }
    s.work = Some(rx);
    s.stage = Stage::Extracting;
    s.queue.state(EntryState::Extracting);
    s.error = None;
    s.meter = Some((meter, bytes, items));
    s.percent = 0;
    s.motion.progress.target(0, now(), 0);
    label(
        s.ui.status,
        "Extraindo para uma nova pasta. As cópias anteriores ficam intactas.",
    );
    update(s);
}
unsafe fn tick(hwnd: HWND, s: &mut State) {
    let Some(rx) = s.work.as_ref() else {
        KillTimer(hwnd, TIMER);
        return;
    };
    let done = match rx.try_recv() {
        Ok(d) => d,
        Err(TryRecvError::Empty) => {
            s.pulse = s.pulse.wrapping_add(1) % 1000;
            if let Some((meter, total, all)) = &s.meter {
                let (bytes, n) = meter.snapshot();
                s.percent = if *total > 0 {
                    bytes
                        .saturating_mul(100)
                        .checked_div(*total)
                        .unwrap_or(0)
                        .min(99) as u32
                } else {
                    n.saturating_mul(100).checked_div(*all).unwrap_or(0).min(99) as u32
                };
                let duration = if motion_on(s) { 135 } else { 0 };
                if s.motion.progress.target(
                    ((s.percent * u32::from(FULL)) / 100) as u16,
                    now(),
                    duration,
                ) && duration > 0
                {
                    SetTimer(hwnd, MOTION_TIMER, 16, None);
                }
                label(
                    s.ui.status,
                    &format!(
                        "Extraindo · {}% · {n}/{all} itens · {:.1} de {:.1} MiB",
                        s.percent,
                        bytes as f64 / 1048576.0,
                        *total as f64 / 1048576.0
                    ),
                );
            }
            InvalidateRect(hwnd, &native_rect(s.layout.bar), 0);
            return;
        }
        Err(TryRecvError::Disconnected) => {
            Done::Failed("A tarefa acabou sem devolver um resultado.".into())
        }
    };
    s.work = None;
    s.meter = None;
    KillTimer(hwnd, TIMER);
    match done {
        Done::Prepared(Ok(p)) => {
            show_info(s, &p.info);
            s.prepared = Some(p);
            let known = s.queue.current().and_then(|e| {
                s.saved
                    .get(&e.path)
                    .filter(|(stamp, out)| file_stamp(&e.path) == Some(*stamp) && out.dir.is_dir())
                    .map(|(_, v)| v.clone())
            });
            if let Some(out) = known {
                if let Some(i) = out.apps.iter().position(Option::is_some) {
                    SendMessageW(s.ui.list, LB_SETCURSEL, i, 0);
                }
                s.extracted = Some(out);
                s.stage = Stage::Complete;
                s.queue.state(EntryState::Complete);
                s.percent = 100;
                s.motion.progress.target(FULL, now(), 0);
                label(s.ui.status, "Cópia extraída já disponível nesta sessão.");
                update(s);
                SetFocus(s.ui.folder);
            } else {
                s.stage = Stage::Prepared;
                s.queue.state(EntryState::Ready);
                label(
                    s.ui.status,
                    "Pacote inspecionado. Extraia para uma nova pasta.",
                );
                update(s);
                SetFocus(s.ui.extract);
            }
        }
        Done::Prepared(Err(e)) | Done::Failed(e) => {
            SendMessageW(s.ui.list, LB_RESETCONTENT, 0, 0);
            label(s.ui.info, "Nenhum pacote disponível.");
            failed(
                s,
                "Não consegui ler o pacote. Veja os detalhes ou escolha outro arquivo.",
                e,
            );
        }
        Done::Extracted(p, result) => {
            s.prepared = Some(p);
            match result {
                Ok(out) => {
                    let available = out.apps.iter().position(Option::is_some);
                    if let Some(i) = available {
                        SendMessageW(s.ui.list, LB_SETCURSEL, i, 0);
                    }
                    s.stage = Stage::Complete;
                    s.queue.state(EntryState::Complete);
                    if let Some(item) = s.queue.current() {
                        if let Some(stamp) = file_stamp(&item.path) {
                            s.saved.insert(item.path.clone(), (stamp, out.clone()));
                        }
                    }
                    s.percent = 100;
                    let duration = if motion_on(s) { 260 } else { 0 };
                    if s.motion.progress.target(FULL, now(), duration) && duration > 0 {
                        SetTimer(hwnd, MOTION_TIMER, 16, None);
                    }
                    s.extracted = Some(out);
                    label(
                        s.ui.status,
                        if available.is_some() {
                            "Extração concluída. Você pode abrir um aplicativo elegível ou só ver os arquivos."
                        } else {
                            "Extração concluída. Não foi encontrado um aplicativo pronto para abrir diretamente."
                        },
                    );
                    update(s);
                    SetFocus(if available.is_some() {
                        s.ui.launch
                    } else {
                        s.ui.folder
                    });
                }
                Err(e) => failed(s, "Extração incompleta. Cópias anteriores preservadas.", e),
            }
        }
    }
}
unsafe fn shell(hwnd: HWND, path: &Path, dir: Option<&Path>) -> Result<(), String> {
    let file = wp(path);
    let verb = w("open");
    let cwd = dir.map(wp);
    let ret = ShellExecuteW(
        hwnd,
        verb.as_ptr(),
        file.as_ptr(),
        null(),
        cwd.as_ref().map_or(null(), |x| x.as_ptr()),
        SW_SHOWNORMAL,
    ) as isize;
    if ret > 32 {
        return Ok(());
    }
    let advice = match ret {
        2 | 3 => "O executável, pasta ou algum requisito não foi encontrado.",
        5 => "O Windows negou a abertura; não altere as proteções para contornar.",
        11 => "O Windows não reconheceu esse executável.",
        26 => "O arquivo está em uso por outro processo.",
        31 => "Não há associação para abrir esse arquivo.",
        _ => "O Windows não abriu o destino.",
    };
    Err(format!("{advice} Código {ret}."))
}

#[repr(C)]
struct Unknown {
    vt: *const UnknownVt,
}
#[repr(C)]
struct UnknownVt {
    qi: unsafe extern "system" fn(*mut Unknown, *const GUID, *mut *mut c_void) -> i32,
    add: unsafe extern "system" fn(*mut Unknown) -> u32,
    release: unsafe extern "system" fn(*mut Unknown) -> u32,
}
#[repr(C)]
struct LinkVt {
    unknown: UnknownVt,
    // IShellLinkW slots before SetWorkingDirectory, per shobjidl.h.
    before_work: [usize; 6],
    set_work: unsafe extern "system" fn(*mut Unknown, *const u16) -> i32,
    before_path: [usize; 10],
    set_path: unsafe extern "system" fn(*mut Unknown, *const u16) -> i32,
}
#[repr(C)]
struct PersistVt {
    unknown: UnknownVt,
    before_save: [usize; 3],
    save: unsafe extern "system" fn(*mut Unknown, *const u16, i32) -> i32,
}
struct Com(*mut Unknown);
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            ((*(*self.0).vt).release)(self.0);
        }
    }
}
fn hr(h: i32) -> Result<(), String> {
    if h < 0 {
        Err(format!(
            "O Windows não conseguiu criar o atalho (0x{h:08X})."
        ))
    } else {
        Ok(())
    }
}
#[link(name = "kernel32")]
extern "system" {
    fn MoveFileW(from: *const u16, to: *const u16) -> i32;
}
unsafe fn create_shortcut(exe: &Path, extracted: &Path, name: &str) -> Result<PathBuf, String> {
    let desktop = known_folder(&DESKTOP)?;
    let scratch = tempfile::Builder::new()
        .prefix("msix-atalho-")
        .tempdir_in(&desktop)
        .map_err(err)?;
    let tmp = scratch.path().join("atalho.lnk");
    let word: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .take(40)
        .collect();
    let word = word.trim();
    let safe = if word.is_empty() { "Aplicativo" } else { word };
    let suffix = extracted
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or("extraido")
        .rsplit('-')
        .next()
        .unwrap_or("extraido");
    let folder = exe.parent().ok_or("Executável sem pasta.")?;
    let mut raw = null_mut();
    let cls = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
    let linkid = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
    let persistid = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);
    hr(CoCreateInstance(
        &cls,
        null_mut(),
        CLSCTX_INPROC_SERVER,
        &linkid,
        &mut raw,
    ))?;
    if raw.is_null() {
        return Err("O Windows não forneceu a interface de atalho.".into());
    }
    let link = Com(raw.cast());
    let vt = &*((*link.0).vt.cast::<LinkVt>());
    hr((vt.set_path)(link.0, wp(exe).as_ptr()))?;
    hr((vt.set_work)(link.0, wp(folder).as_ptr()))?;
    let mut raw = null_mut();
    hr((vt.unknown.qi)(link.0, &persistid, &mut raw))?;
    if raw.is_null() {
        return Err("O Windows não forneceu a interface de persistência.".into());
    }
    let persist = Com(raw.cast());
    let pvt = &*((*persist.0).vt.cast::<PersistVt>());
    hr((pvt.save)(persist.0, wp(&tmp).as_ptr(), 0))?;
    for i in 1..=50 {
        let ending = if i == 1 {
            String::new()
        } else {
            format!(" {i}")
        };
        let final_path = desktop.join(format!("{safe} ({suffix}){ending}.lnk"));
        if MoveFileW(wp(&tmp).as_ptr(), wp(&final_path).as_ptr()) != 0 {
            return Ok(final_path);
        }
        if !final_path.exists() {
            return Err(io_last());
        }
    }
    Err("Já existem atalhos demais com esse nome.".into())
}
unsafe fn act(hwnd: HWND, s: &State, shortcut: bool) {
    let Some(i) = selection(s) else {
        return;
    };
    let Some(out) = s.extracted.as_ref() else {
        return;
    };
    let Some(Some(path)) = out.apps.get(i) else {
        return;
    };
    let Some(info) = s.prepared.as_ref().and_then(|p| p.info.apps.get(i)) else {
        return;
    };
    let kind = if shortcut {
        "Criar um atalho para o executável abaixo?"
    } else {
        "Abrir o executável abaixo?"
    };
    let answer = msg(hwnd,&format!("{kind}\r\n\r\n{}\r\n\r\nConfirme apenas se confiar na origem. A assinatura do pacote não foi verificada. O app pode precisar de dependências ou identidade do pacote.",path.display()),
        MB_YESNO|MB_DEFBUTTON2|MB_ICONWARNING);
    if answer != IDYES {
        return;
    }
    if let Err(e) = supported_pe(path, s.arch) {
        msg(hwnd, &e, MB_ICONERROR);
        return;
    }
    if shortcut {
        match create_shortcut(path, &out.dir, &info.name) {
            Ok(p) => label(s.ui.status, &format!("Atalho criado: {}", p.display())),
            Err(e) => {
                msg(hwnd, &e, MB_ICONERROR);
            }
        }
    } else {
        match shell(hwnd,path,path.parent()) {
            Ok(()) => label(s.ui.status,"Abertura solicitada ao Windows. Se o app fechar, ele pode depender da instalação oficial."),
            Err(e) => { msg(hwnd,&e,MB_ICONERROR); }
        }
    }
}

unsafe extern "system" fn wnd(hwnd: HWND, m: u32, wp_: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_COMMAND && wp_ & 0xffff == STORE {
        let args = APP.with(|a| {
            let a = a.try_borrow().ok()?;
            let s = a.as_ref()?;
            s.work
                .is_none()
                .then(|| (s.store_root.clone(), s.winget.clone(), s.motion.disabled))
        });
        if let Some((root, alias, reduced)) = args {
            let result = store_ui::open(hwnd, &root, &alias, reduced);
            APP.with(|a| {
                if let Ok(mut a) = a.try_borrow_mut() {
                    if let Some(s) = a.as_mut() {
                        match result {
                            Ok(Some(p)) => add_paths(hwnd, s, vec![p]),
                            Ok(None) => {
                                SetFocus(s.ui.store);
                            }
                            Err(e) => {
                                msg(hwnd, &e, MB_ICONERROR);
                                SetFocus(s.ui.store);
                            }
                        }
                    }
                }
            });
            RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
        return 0;
    }
    match m {
        WM_LBUTTONUP => {
            let x = (lp as u16) as i16 as i32;
            let y = ((lp >> 16) as u16) as i16 as i32;
            let clicked = APP.with(|a| {
                let a = a.try_borrow().ok()?;
                let s = a.as_ref()?;
                if s.stage != Stage::Empty {
                    return None;
                }
                for (p, id) in [(s.layout.pkg, OPEN), (s.layout.app, STORE)] {
                    if x >= p.x && x < p.x + p.w && y >= p.y && y < p.y + p.h {
                        return Some(id);
                    }
                }
                None
            });
            if let Some(id) = clicked {
                PostMessageW(hwnd, WM_COMMAND, id, 0);
                return 0;
            }
        }
        WM_GETMINMAXINFO if lp != 0 => {
            let mut bounds = rect(0, 0, wb::MIN_W, wb::MIN_H);
            AdjustWindowRectEx(
                &mut bounds,
                GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
                0,
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            );
            let cap = &mut *(lp as *mut MINMAXINFO);
            cap.ptMinTrackSize = POINT {
                x: bounds.right - bounds.left,
                y: bounds.bottom - bounds.top,
            };
            return 0;
        }
        WM_SIZE if wp_ != SIZE_MINIMIZED as usize => {
            APP.with(|a| {
                if let Ok(mut a) = a.try_borrow_mut() {
                    if let Some(s) = a.as_mut() {
                        reposition(hwnd, s);
                    }
                }
            });
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            APP.with(|a| {
                if let Ok(mut state) = a.try_borrow_mut() {
                    if let Some(s) = state.as_mut() {
                        frames(s, hwnd);
                        update(s);
                    }
                }
            });
            RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
        WM_PAINT => {
            APP.with(|a| {
                let state = a.try_borrow();
                if let Ok(state) = state {
                    paint(hwnd, state.as_ref());
                } else {
                    let mut ps = std::mem::zeroed();
                    BeginPaint(hwnd, &mut ps);
                    EndPaint(hwnd, &ps);
                }
            });
            return 0;
        }
        WM_MEASUREITEM if matches!(wp_, LIST | QUEUE_LIST) && lp != 0 => {
            let info = &mut *(lp as *mut MEASUREITEMSTRUCT);
            info.itemHeight = if wp_ == QUEUE_LIST { 44 } else { 27 };
            return 1;
        }
        WM_DRAWITEM if lp != 0 && (OPEN..=REMOVE).contains(&wp_) => {
            let painted = APP.with(|a| {
                if let Ok(state) = a.try_borrow() {
                    if let Some(s) = state.as_ref() {
                        paint_control(s, &*(lp as *const DRAWITEMSTRUCT));
                        return true;
                    }
                }
                false
            });
            if painted {
                return 1;
            }
        }
        WM_COMMAND | WM_DROPFILES | WM_TIMER | WM_INITIAL | WM_HOVER | WM_CLOSE
        | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => {
            if m == WM_DROPFILES {
                let drop = wp_ as HDROP;
                let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0).min(wb::MAX_QUEUE as u32);
                let mut paths = Vec::new();
                for index in 0..count {
                    let n = DragQueryFileW(drop, index, null_mut(), 0);
                    if n == 0 || n > 32766 {
                        continue;
                    }
                    let mut path = vec![0u16; n as usize + 1];
                    let got = DragQueryFileW(drop, index, path.as_mut_ptr(), path.len() as u32);
                    if got != 0 {
                        paths.push(PathBuf::from(OsString::from_wide(&path[..got as usize])));
                    }
                }
                DragFinish(drop);
                APP.with(|a| {
                    if let Ok(mut a) = a.try_borrow_mut() {
                        if let Some(s) = a.as_mut() {
                            add_paths(hwnd, s, paths);
                        }
                    }
                });
                return 0;
            }
            let handled = APP.with(|a| {
                let Ok(mut a) = a.try_borrow_mut() else {
                    return None;
                };
                let s = a.as_mut()?;
                match m {
                    WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX => {
                        let dc = wp_ as HDC;
                        let child = lp as HWND;
                        let theme = Theme::read();
                        if theme.contrast {
                            SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                            SetBkColor(dc, GetSysColor(COLOR_WINDOW));
                            return Some(GetSysColorBrush(COLOR_WINDOW) as isize);
                        }
                        if child == s.ui.list || child == s.ui.queue_view {
                            SetTextColor(dc, TXT);
                            SetBkColor(dc, WELL);
                            Some(s.ui.well as isize)
                        } else if child == s.ui.info || child == s.ui.detail {
                            SetTextColor(dc, if child == s.ui.info { TXT } else { MUTE });
                            SetBkColor(dc, PANEL);
                            Some(s.ui.panel as isize)
                        } else {
                            SetTextColor(dc, if s.error.is_some() { ERROR_INK } else { TXT });
                            SetBkColor(dc, BG);
                            Some(s.ui.bg as isize)
                        }
                    }
                    WM_COMMAND => {
                        let id = wp_ & 0xffff;
                        let code = (wp_ >> 16) & 0xffff;
                        if id == QUEUE_LIST {
                            if code == LBN_SELCHANGE as usize && s.work.is_none() {
                                let index = SendMessageW(s.ui.queue_view, LB_GETCURSEL, 0, 0);
                                if index >= 0 && s.queue.selected != Some(index as usize) {
                                    activate(hwnd, s, index as usize);
                                }
                            }
                            return Some(0);
                        }
                        if id == LIST {
                            if code == LBN_SELCHANGE as usize {
                                update(s);
                            }
                            return Some(0);
                        }
                        match id {
                            OPEN => {
                                if s.work.is_some() {
                                    return Some(0);
                                }
                                if let Some(p) = choose(hwnd) {
                                    add_paths(hwnd, s, p);
                                }
                            }
                            EXTRACT => extract(hwnd, s),
                            HELP => guide(hwnd),
                            HOME => {
                                if s.stage == Stage::Prepared {
                                    SetFocus(s.ui.extract);
                                } else if s.stage == Stage::Complete {
                                    SetFocus(s.ui.folder);
                                } else {
                                    SetFocus(s.ui.open);
                                }
                            }
                            REMOVE => remove_current(hwnd, s),
                            MOTION => switch_motion(s, hwnd),
                            REASON => {
                                if let Some(e) = s.error.as_ref() {
                                    msg(hwnd, e, MB_ICONERROR);
                                }
                            }
                            LAUNCH => act(hwnd, s, false),
                            SHORTCUT => act(hwnd, s, true),
                            FOLDER => {
                                if let Some(e) = s.extracted.as_ref() {
                                    if let Err(e) = shell(hwnd, &e.dir, None) {
                                        msg(hwnd, &e, MB_ICONERROR);
                                    }
                                }
                            }
                            LOCATE => {
                                if let Err(e) = shell(hwnd, &s.root, None) {
                                    msg(hwnd, &e, MB_ICONERROR);
                                }
                            }
                            _ => return None,
                        }
                        Some(0)
                    }
                    WM_HOVER => {
                        if (OPEN..=REMOVE).contains(&wp_) {
                            let duration = if motion_on(s) { 150 } else { 0 };
                            let h = GetDlgItem(hwnd, wp_ as i32);
                            if s.motion.hover[wp_ - OPEN].target(
                                if lp == 0 { 0 } else { FULL },
                                now(),
                                duration,
                            ) {
                                InvalidateRect(h, null(), 0);
                                if duration > 0 {
                                    SetTimer(hwnd, MOTION_TIMER, 16, None);
                                }
                            }
                        }
                        Some(0)
                    }
                    WM_TIMER => {
                        if wp_ == MOTION_TIMER {
                            frames(s, hwnd);
                        } else if wp_ == TIMER {
                            tick(hwnd, s);
                        }
                        Some(0)
                    }
                    WM_INITIAL => {
                        if motion_on(s) {
                            SetTimer(hwnd, MOTION_TIMER, 16, None);
                        }
                        if let Some(p) = s.initial.take() {
                            add_paths(hwnd, s, vec![p]);
                        }
                        Some(0)
                    }
                    WM_CLOSE => {
                        if s.work.is_some() {
                            msg(
                                hwnd,
                                "Aguarde a tarefa terminar antes de fechar.",
                                MB_ICONINFORMATION,
                            );
                        } else {
                            DestroyWindow(hwnd);
                        }
                        Some(0)
                    }
                    _ => None,
                }
            });
            if let Some(result) = handled {
                return result;
            }
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, m, wp_, lp)
}

pub fn run() {
    unsafe {
        let init = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let result = main_window();
        if init >= 0 {
            CoUninitialize();
        }
        if let Err(e) = result {
            msg(null_mut(), &e, MB_ICONERROR);
        }
    }
}
unsafe fn main_window() -> Result<(), String> {
    let arch = native_arch()?;
    let local = known_folder(&LOCAL)?;
    let winget = local
        .join("Microsoft")
        .join("WindowsApps")
        .join("winget.exe");
    let app = local.join("MSIXPortatil");
    real_dir(&app)?;
    let root = app.join("Pacotes");
    real_dir(&root)?;
    let scratch = app.join("Temporarios");
    real_dir(&scratch)?;
    let store_root = app.join("Downloads Microsoft");
    let motion_marker = app.join("movimento-reduzido");
    let motion = UiMotion::new(motion_marker.is_file());
    let instance = GetModuleHandleW(null());
    let cname = w("MSIXPortatilRoot");
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd),
        hInstance: instance,
        hIcon: {
            let custom = LoadIconW(instance, MAKEINTRESOURCE_ICON);
            if custom.is_null() {
                LoadIconW(null_mut(), IDI_APPLICATION)
            } else {
                custom
            }
        },
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: GetSysColorBrush(COLOR_WINDOW),
        lpszClassName: cname.as_ptr(),
        ..std::mem::zeroed()
    };
    if RegisterClassW(&class) == 0 {
        return Err(io_last());
    }
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    let mut r = RECT {
        left: 0,
        top: 0,
        right: SIZES.0,
        bottom: SIZES.1,
    };
    AdjustWindowRectEx(&mut r, style, 0, WS_EX_CONTROLPARENT);
    let hwnd = CreateWindowExW(
        WS_EX_CONTROLPARENT,
        cname.as_ptr(),
        w(TITLE).as_ptr(),
        style,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        r.right - r.left,
        r.bottom - r.top,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(io_last());
    }
    let ui = layout(hwnd).ok_or("O Windows não conseguiu montar os controles.")?;
    let initial = std::env::args_os().nth(1).map(PathBuf::from);
    let s = State {
        ui,
        root,
        scratch,
        arch,
        work: None,
        prepared: None,
        extracted: None,
        initial,
        stage: Stage::Empty,
        error: None,
        meter: None,
        percent: 0,
        pulse: 0,
        motion,
        motion_marker,
        store_root,
        winget,
        queue: Queue::default(),
        layout: Layout::new(SIZES.0, SIZES.1),
        saved: HashMap::new(),
    };
    APP.with(|app| {
        *app.borrow_mut() = Some(s);
        let mut guard = app.borrow_mut();
        let state = guard.as_mut().unwrap();
        reposition(hwnd, state);
        update(state);
    });
    DragAcceptFiles(hwnd, 1);
    ShowWindow(hwnd, SW_SHOWNORMAL);
    SetFocus(ui.open);
    PostMessageW(hwnd, WM_INITIAL, 0, 0);
    let mut m: MSG = std::mem::zeroed();
    loop {
        let st = GetMessageW(&mut m, null_mut(), 0, 0);
        if st <= 0 {
            break;
        }
        if m.message == WM_KEYDOWN {
            let action = if m.wParam == 0x70 {
                Some(HELP)
            } else if GetKeyState(0x11) < 0 {
                match m.wParam {
                    0x4f => Some(OPEN),
                    0x4c => Some(STORE),
                    0x4d => Some(MOTION),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(action) = action {
                SendMessageW(hwnd, WM_COMMAND, action, 0);
                continue;
            }
        }
        if IsDialogMessageW(hwnd, &mut m) == 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    APP.with(|app| app.borrow_mut().take());
    for f in [
        ui.font,
        ui.title_font,
        ui.heading,
        ui.small_font,
        ui.button_font,
        ui.mono_font,
    ] {
        DeleteObject(f.cast());
    }
    for b in [ui.bg, ui.panel, ui.well, ui.rail_brush] {
        DeleteObject(b.cast());
    }
    Ok(())
}
