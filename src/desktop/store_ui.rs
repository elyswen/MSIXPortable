use super::*;
use msix_portatil::{
    classify_package, mark_download,
    store::{parse_input, MicrosoftUrl, StoreInput},
};
use std::{
    io::Write,
    os::windows::fs::MetadataExt,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::UI::{Controls::EM_SETLIMITTEXT, Input::KeyboardAndMouse::SetActiveWindow};
use windows_sys::Win32::{Networking::WinHttp::*, System::Threading::*};

const WIDTH: i32 = 734;
const HEIGHT: i32 = 493;
const DOWNLOAD: usize = 501;
const USE: usize = 502;
const OFFICIAL: usize = 503;
const CANCEL: usize = 504;
const INPUT: usize = 505;
const RESULTS: usize = 506;
const PULSE: usize = 1;
const SHOP_MOTION: usize = 2;
const MAX: u64 = 4 * 1024 * 1024 * 1024;
const PARENT_CLS: &str = "MSIXPortatilLoja";
struct Internet(*mut c_void);
impl Internet {
    fn new(h: *mut c_void) -> Result<Self, String> {
        if h.is_null() {
            Err(io_last())
        } else {
            Ok(Self(h))
        }
    }
}
impl Drop for Internet {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
#[derive(Default)]
struct Job {
    cancelled: AtomicBool,
    bytes: AtomicU64,
    total: AtomicU64,
}
impl Job {
    fn check(&self) -> Result<(), String> {
        if self.cancelled.load(Relaxed) {
            Err("Download cancelado. Nenhum pacote parcial foi incluído.".into())
        } else {
            Ok(())
        }
    }
}
unsafe fn header(request: &Internet, key: u32) -> Option<String> {
    let mut words = [0u16; 4097];
    let mut bytes = (words.len() * 2) as u32;
    let ok = WinHttpQueryHeaders(
        request.0,
        key,
        null(),
        words.as_mut_ptr().cast(),
        &mut bytes,
        null_mut(),
    );
    if ok == 0 {
        return None;
    }
    let len = words.iter().position(|c| *c == 0).unwrap_or(words.len());
    String::from_utf16(&words[..len]).ok()
}
unsafe fn download_direct(
    mut url: MicrosoftUrl,
    root: &Path,
    job: &Job,
) -> Result<Vec<PathBuf>, String> {
    let session = Internet::new(WinHttpOpen(
        w("MSIX-Portatil/0.3").as_ptr(),
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        null(),
        null(),
        0,
    ))?;
    if WinHttpSetTimeouts(session.0, 10000, 12000, 15000, 15000) == 0 {
        return Err(io_last());
    }
    let dir = tempfile::Builder::new()
        .prefix("microsoft-")
        .tempdir_in(root)
        .map_err(err)?;
    let part = dir.path().join("pacote.part");
    for _ in 0..=5 {
        job.check()?;
        let connection = Internet::new(WinHttpConnect(session.0, w(&url.host).as_ptr(), 443, 0))?;
        let request = Internet::new(WinHttpOpenRequest(
            connection.0,
            w("GET").as_ptr(),
            w(&url.path).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let flags =
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&flags as *const u32).cast(),
            4,
        ) == 0
        {
            return Err("Não foi possível aplicar as restrições ao download HTTPS.".into());
        }
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(format!("Falha HTTP para {}: {}", url.host, io_last()));
        }
        let mut code = 0u32;
        let mut len = 4u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut code as *mut u32).cast(),
            &mut len,
            null_mut(),
        ) == 0
        {
            return Err("Resposta sem status HTTP.".into());
        }
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            let location = header(&request, WINHTTP_QUERY_LOCATION)
                .ok_or("Redirecionamento sem endereço válido.")?;
            url = url.follow(&location)?;
            continue;
        }
        if code != 200 {
            return Err(format!(
                "A Microsoft respondeu HTTP {code}; o pacote pode não estar mais disponível."
            ));
        }
        if header(&request, WINHTTP_QUERY_CONTENT_TYPE).is_some_and(|x| {
            x.to_ascii_lowercase().starts_with("text/") || x.to_ascii_lowercase().contains("json")
        }) {
            return Err("Este endereço retornou uma página, não um pacote. Para página da Store use o Product ID.".into());
        }
        let declared =
            header(&request, WINHTTP_QUERY_CONTENT_LENGTH).and_then(|x| x.parse::<u64>().ok());
        if declared.is_some_and(|n| !(1..=MAX).contains(&n)) {
            return Err("O arquivo ultrapassa o limite de download (4 GiB) ou está vazio.".into());
        }
        job.total.store(declared.unwrap_or(0), Relaxed);
        let mut out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&part)
            .map_err(err)?;
        let mut buffer = [0u8; 65536];
        let mut bytes = 0u64;
        loop {
            job.check()?;
            let mut count = 0;
            if WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut count,
            ) == 0
            {
                return Err(format!("A transferência foi interrompida: {}", io_last()));
            }
            if count == 0 {
                break;
            }
            bytes += u64::from(count);
            if bytes > MAX {
                return Err("O arquivo ultrapassa o limite de download (4 GiB).".into());
            }
            out.write_all(&buffer[..count as usize]).map_err(err)?;
            job.bytes.store(bytes, Relaxed);
        }
        out.flush().map_err(err)?;
        drop(out);
        job.check()?;
        if declared.is_some_and(|n| n != bytes) {
            return Err("Download incompleto. O tamanho recebido não confere.".into());
        }
        let ext = classify_package(&part)?;
        let name = format!("Pacote-Microsoft.{ext}");
        let absolute = dir.path().join(&name);
        fs::rename(&part, &absolute).map_err(err)?;
        mark_download(&absolute)?;
        return Ok(vec![dir.keep().join(name)]);
    }
    Err("O link passou por redirecionamentos demais.".into())
}
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn list_packages(root: &Path) -> Result<Vec<PathBuf>, String> {
    fn collect(
        root: &Path,
        rel: &Path,
        level: usize,
        visits: &mut usize,
        out: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        if level > 4 {
            return Ok(());
        }
        for entry in fs::read_dir(root.join(rel)).map_err(err)? {
            let entry = entry.map_err(err)?;
            *visits += 1;
            if *visits > 1024 {
                return Err("O WinGet criou entradas demais. Revise a pasta manualmente.".into());
            }
            let path = rel.join(entry.file_name());
            let meta = fs::symlink_metadata(entry.path()).map_err(err)?;
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
            if meta.is_dir() {
                collect(root, &path, level + 1, visits, out)?;
            } else if meta.is_file()
                && path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
                    matches!(
                        x.to_ascii_lowercase().as_str(),
                        "msix" | "appx" | "msixbundle" | "appxbundle"
                    )
                })
            {
                if out.len() >= 128 {
                    return Err("Mais de 128 pacotes. Use a pasta manualmente.".into());
                }
                if classify_package(&entry.path()).is_ok() {
                    mark_download(&entry.path())?;
                    out.push(path);
                }
            }
        }
        Ok(())
    }
    let mut results = Vec::new();
    let mut visits = 0;
    collect(root, Path::new(""), 0, &mut visits, &mut results)?;
    results.sort_by(|a, b| {
        a.components()
            .count()
            .cmp(&b.components().count())
            .then(a.cmp(b))
    });
    Ok(results)
}
fn alias_available(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir())
}
unsafe fn winget(id: &str, root: &Path, alias: &Path, job: &Job) -> Result<Vec<PathBuf>, String> {
    if !alias_available(alias) {
        return Err("WinGet não está disponível. Use um arquivo local ou um link HTTPS direto de um pacote Microsoft.".into());
    }
    job.check()?;
    let dir = tempfile::Builder::new()
        .prefix("loja-")
        .tempdir_in(root)
        .map_err(err)?;
    let quote = char::from(34u8).to_string();
    let mut command = OsString::from(&quote);
    command.push(alias.as_os_str());
    command.push(format!(
        "{quote} download --source msstore --id {id} --exact --download-directory {quote}"
    ));
    command.push(dir.path().as_os_str());
    command.push(format!("{quote} --wait"));
    let mut cmd: Vec<u16> = command.encode_wide().chain([0]).collect();
    let mut startup: STARTUPINFOW = std::mem::zeroed();
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut process: PROCESS_INFORMATION = std::mem::zeroed();
    if CreateProcessW(
        wp(alias).as_ptr(),
        cmd.as_mut_ptr(),
        null(),
        null(),
        0,
        CREATE_NEW_CONSOLE,
        null(),
        wp(dir.path()).as_ptr(),
        &startup,
        &mut process,
    ) == 0
    {
        return Err(format!(
            "Não consegui iniciar o WinGet oficial: {}. O modo local continua disponível.",
            io_last()
        ));
    }
    let handle = Handle(process.hProcess);
    CloseHandle(process.hThread);
    loop {
        match WaitForSingleObject(handle.0, 125) {
            WAIT_OBJECT_0 => break,
            WAIT_TIMEOUT => {
                if job.cancelled.load(Relaxed) {
                    if TerminateProcess(handle.0, 1) == 0 {
                        return Err(format!(
                            "Feche a janela do WinGet para cancelar: {}",
                            io_last()
                        ));
                    }
                    WaitForSingleObject(handle.0, 5000);
                    return Err("Download cancelado.".into());
                }
            }
            _ => return Err(io_last()),
        }
    }
    let mut code = 0u32;
    if GetExitCodeProcess(handle.0, &mut code) == 0 {
        return Err(io_last());
    }
    job.check()?;
    if code != 0 {
        return Err(format!("WinGet retornou 0x{code:08X}. Confira a janela oficial: o produto pode exigir conta Entra ID, licença, região compatível ou disponibilidade para download."));
    }
    let paths = list_packages(dir.path())?;
    if paths.is_empty() {
        return Err("O WinGet não trouxe nenhum MSIX/APPX compatível. Pode ser um produto sem pacote offline ou só com instalador .exe/.msi.".into());
    }
    let kept = dir.keep();
    Ok(paths.into_iter().map(|p| kept.join(p)).collect())
}

struct Panel {
    font: HFONT,
    title: HFONT,
    note: HFONT,
    input: HWND,
    list: HWND,
    download: HWND,
    use_btn: HWND,
    official: HWND,
    cancel: HWND,
    status: HWND,
    brush: HBRUSH,
    field: HBRUSH,
    root: PathBuf,
    alias: PathBuf,
    reduced: bool,
    hover: [Tween; 4],
    received: Vec<PathBuf>,
    chosen: Option<PathBuf>,
    job: Option<(Arc<Job>, Receiver<Result<Vec<PathBuf>, String>>, bool)>,
}
thread_local! {static SHOP:RefCell<Option<Panel>>=const {RefCell::new(None)};}
unsafe fn from_edit(hwnd: HWND) -> String {
    let mut buffer = vec![0u16; 4097];
    let n = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..n])
}
unsafe fn refresh(p: &Panel) {
    let valid = parse_input(&from_edit(p.input)).ok();
    let idle = p.job.is_none();
    let enabled = matches!(valid, Some(StoreInput::Direct(_)))
        || (matches!(valid, Some(StoreInput::Product(_))) && alias_available(&p.alias));
    toggle(p.download, idle && enabled);
    toggle(
        p.official,
        idle && matches!(valid, Some(StoreInput::Product(_))),
    );
    toggle(p.input, idle);
    toggle(p.use_btn, idle && !p.received.is_empty());
    label(p.cancel, if idle { "Voltar" } else { "Cancelar download" });
}
unsafe fn start_job(hwnd: HWND, p: &mut Panel) {
    if p.job.is_some() {
        return;
    }
    let data = match parse_input(&from_edit(p.input)) {
        Ok(data) => data,
        Err(e) => {
            label(p.status, &e);
            return;
        }
    };
    let direct = matches!(data, StoreInput::Direct(_));
    let desc= match &data {
        StoreInput::Direct(url)=>format!("Baixar um pacote de {} via HTTPS? Nenhum aplicativo será instalado.",url.host),
        StoreInput::Product(id)=>format!("Consultar a Microsoft Store pelo WinGet para {id}? A Microsoft pode pedir conta ou licença. Nenhum pacote será instalado."),
    };
    if msg(hwnd, &desc, MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION) != IDYES {
        return;
    }
    if SetTimer(hwnd, PULSE, 95, None) == 0 {
        label(p.status, "Não consegui iniciar este download.");
        return;
    }
    let path = p.root.clone();
    let alias = p.alias.clone();
    let job = Arc::new(Job::default());
    let meter = Arc::clone(&job);
    let (tx, rx) = mpsc::channel();
    if let Err(e) = thread::Builder::new().spawn(move || {
        let result = match data {
            StoreInput::Direct(url) => download_direct(url, &path, &meter),
            StoreInput::Product(id) => winget(&id, &path, &alias, &meter),
        };
        let _ = tx.send(result);
    }) {
        KillTimer(hwnd, PULSE);
        label(p.status, &format!("Não consegui iniciar: {e}"));
        return;
    }
    p.received.clear();
    SendMessageW(p.list, LB_RESETCONTENT, 0, 0);
    p.job = Some((job, rx, direct));
    refresh(p);
    label(
        p.status,
        if direct {
            "Conectando ao servidor oficial…"
        } else {
            "Siga os avisos na janela oficial do WinGet. Pressione uma tecla lá quando ele solicitar."
        },
    );
}
unsafe fn tick_job(hwnd: HWND, p: &mut Panel) {
    let Some((job, rx, direct)) = p.job.as_ref() else {
        return;
    };
    let result = match rx.try_recv() {
        Ok(msg) => msg,
        Err(TryRecvError::Empty) => {
            if !job.cancelled.load(Relaxed) && *direct {
                let total = job.total.load(Relaxed);
                let bytes = job.bytes.load(Relaxed);
                if bytes > 0 {
                    let x = bytes as f64 / 1048576.0;
                    let txt = if total > 0 {
                        format!("Baixando · {x:.1} de {:.1} MiB", total as f64 / 1048576.0)
                    } else {
                        format!("Baixando · {x:.1} MiB")
                    };
                    label(p.status, &txt);
                }
            }
            return;
        }
        Err(TryRecvError::Disconnected) => {
            Err("A tarefa de download não retornou um resultado.".into())
        }
    };
    KillTimer(hwnd, PULSE);
    p.job = None;
    match result {
        Ok(files) => {
            for file in &files {
                let display = file.file_name().unwrap_or_default().to_string_lossy();
                SendMessageW(p.list, LB_ADDSTRING, 0, w(&display).as_ptr() as isize);
            }
            p.received = files;
            SendMessageW(p.list, LB_SETCURSEL, 0, 0);
            label(
                p.status,
                "Download concluído. Escolha um pacote para inspecioná-lo no extrator.",
            );
        }
        Err(e) => {
            label(
                p.status,
                "Não deu para baixar. Você ainda pode importar o arquivo local.",
            );
            msg(hwnd, &e, MB_ICONWARNING);
        }
    }
    refresh(p);
    if !p.received.is_empty() {
        SetFocus(p.list);
    }
}
unsafe fn close_panel(hwnd: HWND, p: &mut Panel) {
    if let Some((job, _, _)) = p.job.as_ref() {
        if !job.cancelled.swap(true, Relaxed) {
            label(p.status, "Cancelando… Aguardando o download parar.");
        }
    } else {
        DestroyWindow(hwnd);
    }
}
unsafe fn capture_package(hwnd: HWND, p: &mut Panel) {
    let sel = SendMessageW(p.list, LB_GETCURSEL, 0, 0);
    if sel >= 0 {
        if let Some(path) = p.received.get(sel as usize) {
            p.chosen = Some(path.clone());
            DestroyWindow(hwnd);
        }
    }
}
unsafe fn draw_store(hwnd: HWND, p: &Panel) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    if dc.is_null() {
        return;
    }
    let th = Theme::read();
    let bg = th.get(BG, COLOR_WINDOW);
    let panel = th.get(PANEL, COLOR_WINDOW);
    let line = th.get(STROKE, COLOR_WINDOWTEXT);
    let txt = th.get(TXT, COLOR_WINDOWTEXT);
    let muted = th.get(MUTE, COLOR_WINDOWTEXT);
    fill(dc, &rect(0, 0, WIDTH, HEIGHT), bg);
    ink(
        dc,
        p.note,
        "OBTER PACOTES  /  FONTE OFICIAL",
        rect(26, 18, 654, 20),
        muted,
        DT_LEFT | DT_SINGLELINE,
    );
    ink(
        dc,
        p.title,
        "Loja Microsoft",
        rect(26, 44, 654, 43),
        txt,
        DT_LEFT | DT_SINGLELINE,
    );
    ink(
        dc,
        p.font,
        "Cole o link da loja, um Product ID ou um link HTTPS direto da Microsoft.",
        rect(27, 96, 676, 23),
        muted,
        DT_LEFT | DT_SINGLELINE,
    );
    box_bg(dc, rect(25, 131, 682, 98), panel, line, 12);
    box_bg(dc, rect(25, 250, 682, 144), panel, line, 12);
    ink(
        dc,
        p.note,
        "PACOTES BAIXADOS NESTA JANELA",
        rect(39, 260, 629, 20),
        muted,
        DT_LEFT | DT_SINGLELINE,
    );
    fill(dc, &rect(26, 458, 681, 1), line);
    ink(
        dc,
        p.note,
        "SEM INSTALAÇÃO AUTOMÁTICA  /  NÃO CONFERE NEM ALTERA LICENÇAS",
        rect(26, 468, 682, 18),
        muted,
        DT_SINGLELINE,
    );
    EndPaint(hwnd, &ps);
}
unsafe extern "system" fn store_wnd(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_ERASEBKGND {
        return 1;
    }
    let r = SHOP.with(|c| {
        let mut panel = c.try_borrow_mut().ok()?;
        let p = panel.as_mut()?;
        match message {
            WM_PAINT => {
                draw_store(hwnd, p);
                Some(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let dc = wparam as HDC;
                let th = Theme::read();
                if th.contrast {
                    return None;
                }
                let is_status = lparam as HWND == p.status;
                SetBkColor(dc, if is_status { BG } else { WELL });
                SetTextColor(dc, TXT);
                Some(if is_status { p.brush } else { p.field } as isize)
            }
            WM_DRAWITEM if lparam != 0 && matches!(wparam, DOWNLOAD | USE | OFFICIAL | CANCEL) => {
                let item = &*(lparam as *const DRAWITEMSTRUCT);
                let th = Theme::read();
                let primary =
                    matches!(wparam, DOWNLOAD | USE) && item.itemState & ODS_DISABLED == 0;
                let box_color = if primary {
                    th.get(ACCENT, COLOR_HIGHLIGHT)
                } else {
                    th.get(PANEL, COLOR_WINDOW)
                };
                let text = if item.itemState & ODS_DISABLED != 0 {
                    th.get(DISABLED, COLOR_GRAYTEXT)
                } else if primary {
                    th.get(BG, COLOR_HIGHLIGHTTEXT)
                } else {
                    th.get(TXT, COLOR_WINDOWTEXT)
                };
                let pressed = item.itemState & ODS_SELECTED != 0;
                let focus = item.itemState & ODS_FOCUS != 0;
                let level = p.hover[wparam - DOWNLOAD].value(now());
                let box_color = if th.contrast || item.itemState & ODS_DISABLED != 0 {
                    box_color
                } else if primary {
                    mix(box_color, gray(218), level)
                } else {
                    mix(box_color, gray(43), level)
                };
                fill(
                    item.hDC,
                    &item.rcItem,
                    th.get(
                        if wparam == DOWNLOAD || wparam == OFFICIAL {
                            PANEL
                        } else {
                            BG
                        },
                        COLOR_WINDOW,
                    ),
                );
                box_bg(
                    item.hDC,
                    item.rcItem,
                    if pressed && !th.contrast {
                        gray(if primary { 206 } else { 43 })
                    } else {
                        box_color
                    },
                    th.get(if focus { TXT } else { STROKE }, COLOR_WINDOWTEXT),
                    9,
                );
                if focus {
                    let mut r = item.rcItem;
                    r.left += 4;
                    r.top += 4;
                    r.right -= 4;
                    r.bottom -= 4;
                    DrawFocusRect(item.hDC, &r);
                }
                let mut cap = [0u16; 96];
                let n = GetWindowTextW(item.hwndItem, cap.as_mut_ptr(), 96).max(0) as usize;
                ink(
                    item.hDC,
                    p.font,
                    &String::from_utf16_lossy(&cap[..n]),
                    item.rcItem,
                    text,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                Some(1)
            }
            WM_HOVER => {
                if (DOWNLOAD..=CANCEL).contains(&wparam) {
                    let animate = !p.reduced && os_motion() && !Theme::read().contrast;
                    if p.hover[wparam - DOWNLOAD].target(
                        if lparam == 0 { 0 } else { FULL },
                        now(),
                        if animate { 150 } else { 0 },
                    ) {
                        InvalidateRect(GetDlgItem(hwnd, wparam as i32), null(), 0);
                        if animate {
                            SetTimer(hwnd, SHOP_MOTION, 16, None);
                        }
                    }
                }
                Some(0)
            }
            WM_TIMER => {
                if wparam == SHOP_MOTION {
                    for ctl in [p.download, p.use_btn, p.official, p.cancel] {
                        InvalidateRect(ctl, null(), 0);
                    }
                    if !p.hover.iter().any(|x| x.active(now())) {
                        KillTimer(hwnd, SHOP_MOTION);
                    }
                } else if wparam == PULSE {
                    tick_job(hwnd, p);
                }
                Some(0)
            }
            WM_CLOSE => {
                close_panel(hwnd, p);
                Some(0)
            }
            WM_COMMAND => {
                let id = wparam & 0xffff;
                match id {
                    INPUT => {
                        refresh(p);
                        if p.job.is_none() && p.received.is_empty() {
                            let input = from_edit(p.input);
                            let hint = match parse_input(&input) {
                                Ok(StoreInput::Product(id)) if alias_available(&p.alias) => {
                                    format!("Produto {id} · O WinGet pode pedir conta ou licença.")
                                }
                                Ok(StoreInput::Product(_)) => "WinGet indisponível neste PC. Use um link direto Microsoft ou um pacote local.".into(),
                                Ok(StoreInput::Direct(url)) => {
                                    format!("Origem: {} · HTTPS direto, sem WinGet.", url.host)
                                }
                                Err(_) if input.is_empty() => {
                                    "Cole o link oficial ou o Product ID da Store.".into()
                                }
                                Err(e) => e,
                            };
                            label(p.status, &hint);
                        }
                    }
                    DOWNLOAD => start_job(hwnd, p),
                    USE => capture_package(hwnd, p),
                    RESULTS if (wparam >> 16) & 0xffff == LBN_DBLCLK as usize => {
                        capture_package(hwnd, p)
                    }
                    OFFICIAL => {
                        if let Ok(StoreInput::Product(id)) = parse_input(&from_edit(p.input)) {
                            // The only URL handed to Shell is reconstructed from a validated Product ID.
                            let link = format!("https://apps.microsoft.com/detail/{id}");
                            if let Err(e) = shell(hwnd, Path::new(&link), None) {
                                msg(hwnd, &e, MB_ICONERROR);
                            }
                        }
                    }
                    CANCEL | 2 => close_panel(hwnd, p),
                    _ => return None,
                }
                Some(0)
            }
            _ => None,
        }
    });
    if let Some(v) = r {
        return v;
    }
    if message == WM_PAINT {
        let mut ps = std::mem::zeroed();
        BeginPaint(hwnd, &mut ps);
        EndPaint(hwnd, &ps);
        return 0;
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}
pub(super) unsafe fn open(
    owner: HWND,
    root: &Path,
    alias: &Path,
    reduced: bool,
) -> Result<Option<PathBuf>, String> {
    real_dir(root)?;
    let instance = GetModuleHandleW(null());
    let classname = w(PARENT_CLS);
    let class = WNDCLASSW {
        lpfnWndProc: Some(store_wnd),
        hInstance: instance,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: classname.as_ptr(),
        ..std::mem::zeroed()
    };
    if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(io_last());
    }
    let style = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let ex = WS_EX_CONTROLPARENT | WS_EX_DLGMODALFRAME;
    let mut bounds = rect(0, 0, WIDTH, HEIGHT);
    AdjustWindowRectEx(&mut bounds, style, 0, ex);
    let mut owner_rect: RECT = std::mem::zeroed();
    GetWindowRect(owner, &mut owner_rect);
    let width = bounds.right - bounds.left;
    let height = bounds.bottom - bounds.top;
    let hwnd = CreateWindowExW(
        ex,
        classname.as_ptr(),
        w("MSIX Portátil · Loja Microsoft").as_ptr(),
        style,
        owner_rect.left + ((owner_rect.right - owner_rect.left - width) / 2).max(0),
        owner_rect.top + ((owner_rect.bottom - owner_rect.top - height) / 2).max(0),
        width,
        height,
        owner,
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return Err(io_last());
    }
    let f = font(16, 400);
    let title = font(32, 700);
    let note = font(13, 650);
    let button = |caption, r, id| {
        child(
            hwnd,
            "BUTTON",
            caption,
            WS_TABSTOP | BS_OWNERDRAW as u32,
            r,
            id,
            f,
        )
    };
    let input = child(
        hwnd,
        "EDIT",
        "",
        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        (39, 145, 653, 32),
        INPUT,
        f,
    );
    SendMessageW(input, EM_SETLIMITTEXT, 4096, 0);
    let download = button("Baixar pacote", (39, 184, 173, 34), DOWNLOAD);
    let official = button("Abrir página oficial", (223, 184, 176, 34), OFFICIAL);
    let list = child(
        hwnd,
        "LISTBOX",
        "",
        WS_TABSTOP | WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32,
        (39, 286, 653, 92),
        RESULTS,
        f,
    );
    let use_btn = button("Usar no extrator", (25, 403, 173, 35), USE);
    let cancel = button("Voltar", (216, 403, 178, 35), CANCEL);
    let status = child(
        hwnd,
        "STATIC",
        if alias_available(alias) {
            "O WinGet pode pedir uma conta. Links diretos não dependem do WinGet."
        } else {
            "WinGet não detectado. O download por link direto da Microsoft continua disponível."
        },
        0,
        (405, 400, 289, 56),
        0,
        note,
    );
    for (control, id) in [
        (download, DOWNLOAD),
        (use_btn, USE),
        (official, OFFICIAL),
        (cancel, CANCEL),
    ] {
        SetWindowSubclass(control, Some(watch_button), id, hwnd as usize);
    }
    let p = Panel {
        font: f,
        title,
        note,
        input,
        list,
        download,
        use_btn,
        official,
        cancel,
        status,
        brush: CreateSolidBrush(BG),
        field: CreateSolidBrush(WELL),
        root: root.into(),
        alias: alias.into(),
        reduced,
        hover: [Tween::default(); 4],
        received: Vec::new(),
        chosen: None,
        job: None,
    };
    SHOP.with(|s| *s.borrow_mut() = Some(p));
    SHOP.with(|s| {
        if let Some(p) = s.borrow().as_ref() {
            refresh(p);
        }
    });
    enable_window(owner, 0);
    ShowWindow(hwnd, SW_SHOW);
    SetFocus(input);
    let mut m: MSG = std::mem::zeroed();
    while IsWindow(hwnd) != 0 {
        let st = GetMessageW(&mut m, null_mut(), 0, 0);
        if st <= 0 {
            if st == 0 {
                PostQuitMessage(m.wParam as i32);
            }
            break;
        }
        if IsDialogMessageW(hwnd, &mut m) == 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    enable_window(owner, 1);
    SetActiveWindow(owner);
    let out = SHOP.with(|s| s.borrow_mut().take());
    if let Some(p) = out {
        for f in [p.font, p.title, p.note] {
            DeleteObject(f.cast());
        }
        for b in [p.brush, p.field] {
            DeleteObject(b.cast());
        }
        Ok(p.chosen)
    } else {
        Ok(None)
    }
}
