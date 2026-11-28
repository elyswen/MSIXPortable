//! Offscreen capture of the same layout/scene used by the Windows workbench.
//! The native Windows controls are represented by their computed rectangles and real UI state.
use msix_portatil::{
    prepare,
    workbench::{self as wb, r, Draw, EntryState, Layout, Phase, Queue, Rect, SceneInput, Style},
    Arch, Progress,
};
use std::{
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

fn escaped(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn fill(v: u8) -> String {
    format!("#{v:02x}{v:02x}{v:02x}")
}
fn box_at(out: &mut String, r: Rect, bg: u8, border: u8, radius: i32) {
    if r.w > 0 && r.h > 0 {
        let _ = write!(
            out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{}" stroke="{}"/>"#,
            r.x,
            r.y,
            r.w,
            r.h,
            radius / 2,
            fill(bg),
            fill(border)
        );
    }
}
fn text_at(out: &mut String, r: Rect, s: &str, gray: u8, style: Style, center: bool) {
    let (px, weight) = match style {
        Style::Title => (34, 700),
        Style::Brand => (19, 650),
        Style::Strong => (15, 600),
        Style::Body => (16, 400),
        Style::Small => (14, 400),
        Style::Mono => (12, 650),
    };
    let approx = (r.w.max(0) / (px / 2)).max(0) as usize;
    let s = if s.chars().count() > approx && approx > 2 {
        format!("{}…", s.chars().take(approx - 1).collect::<String>())
    } else {
        s.to_string()
    };
    let x = if center { r.x + r.w / 2 } else { r.x };
    let y = r.y + r.h / 2 + px / 3;
    let _ = write!(
        out,
        r#"<text x="{x}" y="{y}" font-family="'Segoe UI', 'Liberation Sans', sans-serif" text-anchor="{}" font-size="{px}" font-weight="{weight}" fill="{}">{}</text>"#,
        if center { "middle" } else { "start" },
        fill(gray),
        escaped(&s)
    );
}
fn button(out: &mut String, p: Rect, text: &str, primary: bool, rail: bool) {
    box_at(
        out,
        p,
        if primary {
            245
        } else if rail {
            29
        } else {
            23
        },
        if primary { 245 } else { 58 },
        10,
    );
    text_at(
        out,
        if rail {
            r(p.x + 11, p.y, p.w - 15, p.h)
        } else {
            p
        },
        text,
        if primary { 11 } else { 245 },
        Style::Strong,
        !rail,
    );
}
struct Snapshot<'a> {
    q: &'a Queue,
    phase: Phase,
    labels: &'a [String],
    apps: &'a [(String, bool)],
    detail: &'a str,
    status: &'a str,
    ready: bool,
}
fn capture(path: &Path, l: Layout, s: Snapshot) -> std::io::Result<()> {
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}">"#,
        l.w, l.h, l.w, l.h
    );
    for d in wb::scene(
        &l,
        SceneInput {
            phase: s.phase,
            count: s.q.entries.len(),
            no_apps: s.apps.is_empty(),
            progress: if s.phase == Phase::Complete { 1024 } else { 0 },
            pulse: 0,
            shift: 0,
        },
    ) {
        match d {
            Draw::Box(b, bg, border, r) => box_at(&mut out, b, bg, border, r),
            Draw::Text(b, t, c, st) => text_at(&mut out, b, &t, c, st, false),
            Draw::Stroke(points, c, width) => {
                let points = points
                    .iter()
                    .map(|(x, y)| format!("{x},{y}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                let _ = write!(
                    out,
                    r#"<polyline points="{points}" fill="none" stroke="{}" stroke-width="{width}" stroke-linejoin="round"/>"#,
                    fill(c)
                );
            }
        }
    }
    button(&mut out, l.nav_home, "Área de trabalho", false, true);
    button(&mut out, l.nav_store, "Loja Microsoft", false, true);
    button(&mut out, l.nav_files, "Meus arquivos", false, true);
    button(&mut out, l.motion, "Movimento: ligado", false, true);
    button(&mut out, l.help, "Guia · F1", false, false);
    button(
        &mut out,
        l.open,
        "Adicionar pacotes…",
        s.phase == Phase::Welcome,
        false,
    );
    if s.q.selected.is_some() {
        button(&mut out, l.queue_remove, "Remover da fila", false, true);
    }
    for (i, e) in
        s.q.entries
            .iter()
            .take(((l.queue.h - 5) / 44) as usize)
            .enumerate()
    {
        let row = r(
            l.queue.x + 2,
            l.queue.y + 2 + i as i32 * 44,
            l.queue.w - 4,
            44,
        );
        if s.q.selected == Some(i) {
            box_at(&mut out, row, 51, 51, 4);
        }
        text_at(
            &mut out,
            r(row.x + 7, row.y + 1, row.w - 14, 24),
            &e.path.file_name().unwrap_or_default().to_string_lossy(),
            245,
            Style::Small,
            false,
        );
        text_at(
            &mut out,
            r(row.x + 7, row.y + 25, row.w - 14, 17),
            e.state.label(),
            179,
            Style::Mono,
            false,
        );
    }
    for (i, label) in s
        .labels
        .iter()
        .take(if s.phase == Phase::Welcome { 0 } else { 6 })
        .enumerate()
    {
        text_at(
            &mut out,
            r(l.info.x, l.info.y + i as i32 * 24, l.info.w, 24),
            label,
            if i < 2 { 245 } else { 179 },
            Style::Body,
            false,
        );
    }
    for (i, (label, ineligible)) in s
        .apps
        .iter()
        .take(((l.apps.h - 4) / 27) as usize)
        .enumerate()
    {
        let row = r(l.apps.x + 2, l.apps.y + 2 + i as i32 * 27, l.apps.w - 4, 27);
        if i == 0 {
            box_at(&mut out, row, 51, 51, 4);
        }
        text_at(
            &mut out,
            r(row.x + 7, row.y, row.w - 14, row.h),
            &format!(
                "{label}{}",
                if *ineligible {
                    " · somente extração"
                } else {
                    ""
                }
            ),
            245,
            Style::Small,
            false,
        );
    }
    if s.phase != Phase::Welcome {
        text_at(&mut out, l.detail, s.detail, 179, Style::Small, false);
    }
    text_at(
        &mut out,
        wb::r(l.status.x, l.status.y, l.hero.w, l.status.h),
        s.status,
        245,
        Style::Small,
        false,
    );
    if s.phase == Phase::Ready {
        button(&mut out, l.extract, "Extrair em nova pasta", true, false);
    }
    if s.phase == Phase::Complete {
        button(&mut out, l.folder, "Abrir pasta", !s.ready, false);
        if s.ready {
            button(&mut out, l.launch, "Abrir aplicativo…", true, false);
            button(&mut out, l.shortcut, "Criar atalho…", false, false);
        }
    }
    out.push_str("</svg>");
    fs::write(path, out)
}

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let sample = PathBuf::from(
        args.next()
            .ok_or("Usage: verify_workbench APPXBUNDLE OUTPUT_DIR")?,
    );
    let out = PathBuf::from(args.next().ok_or("Output directory missing")?);
    let io = |e: std::io::Error| e.to_string();
    fs::create_dir_all(&out).map_err(io)?;
    let mount = tempfile::tempdir().map_err(io)?;
    let mut q = Queue::default();
    capture(
        &out.join("01-bem-vindo.svg"),
        Layout::new(1020, 665),
        Snapshot {
            q: &q,
            phase: Phase::Welcome,
            labels: &[
                "Adicione um pacote para ver os detalhes.".into(),
                "Nenhuma instalação feita nesta etapa.".into(),
            ],
            apps: &[],
            detail: "Use apenas pacotes de origem confiável.",
            status: "Use pacotes locais ou a Loja Microsoft.",
            ready: false,
        },
    )
    .map_err(io)?;
    let a = mount.path().join("Amostra.appxbundle");
    let b = mount.path().join("Segunda-copia.appxbundle");
    fs::copy(sample, &a).map_err(io)?;
    fs::copy(&a, &b).map_err(io)?;
    let idx = q.insert(a.clone()).ok_or("Queue capacity")?;
    assert_eq!(q.insert(a.clone()), Some(idx));
    q.insert(b.clone());
    q.select(idx);
    q.state(EntryState::Inspecting);
    let mut inspected = prepare(&a, mount.path(), Arch::X64)?;
    assert_eq!(inspected.info.arch, "x64");
    q.state(EntryState::Ready);
    let info = &inspected.info;
    let labels = vec![
        info.source.clone(),
        info.name.clone(),
        format!(
            "v{} · {} · {:.1} MiB",
            info.version,
            info.arch,
            info.expanded as f64 / 1048576.0
        ),
        format!("Editor declarado: {}", info.publisher),
        "Assinatura não verificada.".into(),
    ];
    let apps = info
        .apps
        .iter()
        .map(|app| (app.name.clone(), app.why.is_some()))
        .collect::<Vec<_>>();
    capture(
        &out.join("02-inspecao-compacta.svg"),
        Layout::new(wb::MIN_W, wb::MIN_H),
        Snapshot {
            q: &q,
            phase: Phase::Ready,
            labels: &labels,
            apps: &apps,
            detail: "Confira o executável antes de abrir.",
            status: "Pacote inspecionado. Extraia para uma nova pasta.",
            ready: false,
        },
    )
    .map_err(io)?;
    q.state(EntryState::Extracting);
    let meter = Progress::default();
    let files = inspected.extract_metered(mount.path(), Arch::X64, &meter)?;
    assert_eq!(
        meter.snapshot(),
        (inspected.info.expanded, inspected.entry_count())
    );
    assert!(files
        .apps
        .first()
        .and_then(|x| x.as_ref())
        .is_some_and(|p| p.is_file()));
    q.state(EntryState::Complete);
    let second_index = q.insert(b.clone()).ok_or("Queue capacity")?;
    q.select(second_index);
    q.state(EntryState::Inspecting);
    let _second = prepare(&b, mount.path(), Arch::X64)?;
    q.state(EntryState::Ready);
    q.select(idx);
    assert_eq!(q.current().map(|s| s.state), Some(EntryState::Complete));
    capture(
        &out.join("03-concluido.svg"),
        Layout::new(1020, 665),
        Snapshot {
            q: &q,
            phase: Phase::Complete,
            labels: &labels,
            apps: &apps,
            detail: "Possível modo portátil: bin/Amostra.exe",
            status: "Extração concluída. Nada foi executado automaticamente.",
            ready: true,
        },
    )
    .map_err(io)?;
    assert!(q.remove(idx).is_some());
    assert!(files.dir.exists());
    println!("Validated the queue → manifest → metered extraction → selection → remove without file deletion; rendered 3 states.");
    Ok(())
}
