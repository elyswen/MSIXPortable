use std::path::{Path, PathBuf};
pub const MAX_QUEUE: usize = 32;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Welcome,
    Inspect,
    Ready,
    Extract,
    Complete,
    Error,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryState {
    Waiting,
    Inspecting,
    Ready,
    Extracting,
    Complete,
    Error,
}
impl EntryState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "Aguardando",
            Self::Inspecting => "Lendo",
            Self::Ready => "Pronto",
            Self::Extracting => "Extraindo",
            Self::Complete => "Concluído",
            Self::Error => "Erro",
        }
    }
}
#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub state: EntryState,
}
#[derive(Default, Debug)]
pub struct Queue {
    pub entries: Vec<Entry>,
    pub selected: Option<usize>,
}
impl Queue {
    /// Deduplicate exact file paths. The caller resolves paths for its platform.
    pub fn insert(&mut self, path: PathBuf) -> Option<usize> {
        if let Some(index) = self.entries.iter().position(|e| e.path == path) {
            return Some(index);
        }
        if self.entries.len() >= MAX_QUEUE {
            return None;
        }
        let i = self.entries.len();
        self.entries.push(Entry {
            path,
            state: EntryState::Waiting,
        });
        Some(i)
    }
    pub fn select(&mut self, i: usize) -> bool {
        if i >= self.entries.len() {
            return false;
        }
        self.selected = Some(i);
        true
    }
    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.selected?)
    }
    pub fn state(&mut self, state: EntryState) {
        if let Some(i) = self.selected {
            if let Some(e) = self.entries.get_mut(i) {
                e.state = state;
            }
        }
    }
    pub fn remove(&mut self, index: usize) -> Option<Entry> {
        if index >= self.entries.len() {
            return None;
        }
        let entry = self.entries.remove(index);
        self.selected = self.selected.and_then(|i| match i.cmp(&index) {
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(i - 1),
            std::cmp::Ordering::Less => Some(i),
        });
        Some(entry)
    }
}
pub fn is_package(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "appx" | "msix" | "appxbundle" | "msixbundle"
        )
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
pub fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn inside(self, n: i32) -> Self {
        r(self.x + n, self.y + n, self.w - 2 * n, self.h - 2 * n)
    }
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub rail: i32,
    pub nav_home: Rect,
    pub nav_store: Rect,
    pub nav_files: Rect,
    pub queue: Rect,
    pub queue_remove: Rect,
    pub motion: Rect,
    pub help: Rect,
    pub open: Rect,
    pub hero: Rect,
    pub pkg: Rect,
    pub app: Rect,
    pub info: Rect,
    pub apps: Rect,
    pub detail: Rect,
    pub bar: Rect,
    pub status: Rect,
    pub error: Rect,
    pub extract: Rect,
    pub launch: Rect,
    pub shortcut: Rect,
    pub folder: Rect,
}
pub const MIN_W: i32 = 826;
pub const MIN_H: i32 = 596;
impl Layout {
    pub fn new(w: i32, h: i32) -> Self {
        let w = w.max(MIN_W);
        let h = h.max(MIN_H);
        let rail = if w < 920 { 188 } else { 218 };
        let x = rail + 25;
        let right = w - 25;
        let width = right - x;
        let tile = (width - 14) / 2;
        let divider = h - 112;
        let body = divider - 268;
        Self {
            w,
            h,
            rail,
            nav_home: r(12, 109, rail - 24, 37),
            nav_store: r(12, 151, rail - 24, 37),
            nav_files: r(12, 193, rail - 24, 37),
            queue: r(13, 283, rail - 26, (h - 397).max(110)),
            queue_remove: r(12, h - 105, rail - 24, 31),
            motion: r(12, h - 64, rail - 24, 30),
            help: r(right - 78, 31, 78, 34),
            open: r(right - 188, 157, 170, 41),
            hero: r(x, 94, width, 145),
            pkg: r(x, 251, tile, body),
            app: r(x + tile + 14, 251, width - tile - 14, body),
            info: r(x + 15, 295, tile - 30, body - 57),
            apps: r(x + tile + 29, 295, width - tile - 44, body - 98),
            detail: r(x + tile + 29, divider - 60, width - tile - 44, 38),
            status: r(x, divider + 13, width - 166, 38),
            error: r(right - 151, divider + 14, 151, 36),
            bar: r(x, divider, width, 4),
            extract: r(right - 188, h - 50, 188, 35),
            launch: r(right - 188, h - 50, 188, 35),
            shortcut: r(right - 344, h - 50, 143, 35),
            folder: r(right - 508, h - 50, 151, 35),
        }
    }
}
pub const BLACK: u8 = 11;
pub const RAIL: u8 = 17;
pub const PANEL: u8 = 24;
pub const WELL: u8 = 16;
pub const LINE: u8 = 56;
pub const WHITE: u8 = 245;
pub const MUTED: u8 = 179;
pub const OFF: u8 = 140;

#[derive(Clone, Debug)]
pub enum Draw {
    Box(Rect, u8, u8, i32),
    Text(Rect, String, u8, Style),
    Stroke(Vec<(i32, i32)>, u8, i32),
}
#[derive(Clone, Copy, Debug)]
pub enum Style {
    Title,
    Brand,
    Strong,
    Body,
    Small,
    Mono,
}
pub struct SceneInput {
    pub phase: Phase,
    pub count: usize,
    pub no_apps: bool,
    pub progress: u16,
    pub pulse: u16,
    pub shift: i32,
}
pub fn scene(l: &Layout, data: SceneInput) -> Vec<Draw> {
    let mut d = Vec::new();
    macro_rules! bx {
        ($a:expr,$b:expr,$c:expr,$radius:expr) => {
            d.push(Draw::Box($a, $b, $c, $radius))
        };
    }
    macro_rules! tx {
        ($a:expr,$s:expr,$c:expr,$f:ident) => {
            d.push(Draw::Text($a, $s.into(), $c, Style::$f))
        };
    }
    bx!(r(0, 0, l.w, l.h), BLACK, BLACK, 0);
    bx!(r(0, 0, l.rail, l.h), RAIL, RAIL, 0);
    bx!(r(l.rail, 0, 1, l.h), LINE, LINE, 0);
    bx!(r(15, 19, 37, 39), 40, 65, 11);
    d.push(Draw::Stroke(
        vec![
            (23, 33),
            (33, 27),
            (44, 33),
            (44, 45),
            (33, 52),
            (23, 45),
            (23, 33),
            (33, 39),
            (44, 33),
        ],
        WHITE,
        2,
    ));
    d.push(Draw::Stroke(vec![(33, 39), (33, 52)], WHITE, 1));
    tx!(r(62, 21, l.rail - 66, 24), "MSIX Portátil", WHITE, Brand);
    tx!(r(62, 45, l.rail - 66, 18), "UTILITÁRIO LOCAL", MUTED, Mono);
    tx!(r(14, 83, l.rail - 25, 18), "FERRAMENTAS", MUTED, Mono);
    bx!(r(13, 247, l.rail - 27, 1), LINE, LINE, 0);
    tx!(
        r(14, 260, l.rail - 25, 19),
        format!("FILA DA SESSÃO · {}", data.count),
        MUTED,
        Mono
    );
    if data.count == 0 {
        tx!(
            r(14, 292, l.rail - 23, 22),
            "Sua fila está vazia.",
            MUTED,
            Small
        );
        tx!(
            r(14, 317, l.rail - 23, 22),
            "Arraste arquivos aqui.",
            OFF,
            Small
        );
    } else {
        bx!(l.queue, WELL, LINE, 8);
    }
    tx!(
        r(14, l.h - 24, l.rail - 26, 16),
        "V0.4.0  /  WINDOWS X64",
        OFF,
        Mono
    );
    let x = l.hero.x;
    tx!(
        r(x, 24, l.hero.w - 100, 22),
        "ÁREA DE TRABALHO",
        MUTED,
        Mono
    );
    tx!(
        r(x, 46, l.hero.w - 100, 27),
        "Pacotes portáteis",
        WHITE,
        Brand
    );
    bx!(l.hero, 29, 64, 15);
    let section = match data.phase {
        Phase::Welcome => "01  /  IMPORTAR",
        Phase::Inspect => "02  /  INSPECIONAR",
        Phase::Ready => "02  /  INSPECIONADO",
        Phase::Extract => "03  /  EXTRAIR",
        Phase::Complete => "04  /  CONCLUÍDO",
        Phase::Error => "ATENÇÃO  /  REVISAR",
    };
    tx!(r(x + 18, 110, l.hero.w - 36, 18), section, MUTED, Mono);
    let (title, desc) = match data.phase {
        Phase::Welcome => (
            "Bem-vindo.",
            "Arraste pacotes para a fila ou adicione pelo computador.",
        ),
        Phase::Inspect => ("Lendo o pacote", "O manifesto está sendo analisado."),
        Phase::Ready => ("Pronto para extrair", "Confira os apps e a arquitetura."),
        Phase::Extract => ("Extraindo arquivos", "As cópias anteriores ficam intactas."),
        Phase::Complete => (
            "Extração concluída",
            "Escolha um aplicativo, abra a pasta ou crie um atalho.",
        ),
        Phase::Error => (
            "Não deu pra continuar",
            "Consulte os detalhes. Nenhum arquivo anterior foi alterado.",
        ),
    };
    tx!(
        r(x + 17, 135 + data.shift, l.hero.w - 205, 48),
        title,
        WHITE,
        Title
    );
    tx!(
        r(x + 18, 186 + data.shift, l.hero.w - 205, 22),
        desc,
        MUTED,
        Small
    );
    if data.phase == Phase::Welcome {
        tx!(
            r(x + 18, 216, l.hero.w - 38, 15),
            "MSIX  /  APPX  /  MSIXBUNDLE  /  APPXBUNDLE",
            OFF,
            Mono
        );
    }
    bx!(l.pkg, PANEL, LINE, 12);
    bx!(l.app, PANEL, LINE, 12);
    if data.phase == Phase::Welcome {
        tx!(
            r(l.pkg.x + 15, 264, l.pkg.w - 30, 20),
            "01   /   NO COMPUTADOR",
            MUTED,
            Mono
        );
        tx!(
            r(l.app.x + 15, 264, l.app.w - 30, 20),
            "02   /   FONTE OFICIAL",
            MUTED,
            Mono
        );
        tx!(
            r(l.pkg.x + 15, 295, l.pkg.w - 30, 28),
            "Importar arquivos",
            WHITE,
            Brand
        );
        tx!(
            r(l.app.x + 15, 295, l.app.w - 30, 28),
            "Loja Microsoft",
            WHITE,
            Brand
        );
        for (i, v) in [
            "Selecione vários pacotes de uma vez.",
            "Confira antes de extrair.",
            "Você escolhe o que abrir.",
        ]
        .into_iter()
        .enumerate()
        {
            tx!(
                r(l.pkg.x + 15, 337 + 26 * i as i32, l.pkg.w - 30, 23),
                v,
                MUTED,
                Small
            );
        }
        for (i, v) in [
            "Cole um link ou ID de produto.",
            "Usa WinGet se estiver disponível.",
            "Link direto não exige WinGet.",
        ]
        .into_iter()
        .enumerate()
        {
            tx!(
                r(l.app.x + 15, 337 + 26 * i as i32, l.app.w - 30, 23),
                v,
                MUTED,
                Small
            );
        }
        tx!(
            r(l.pkg.x + 15, l.pkg.y + l.pkg.h - 32, l.pkg.w - 30, 17),
            "CTRL + O",
            MUTED,
            Mono
        );
        tx!(
            r(l.app.x + 15, l.app.y + l.app.h - 32, l.app.w - 30, 17),
            "CTRL + L",
            MUTED,
            Mono
        );
    } else {
        tx!(
            r(l.pkg.x + 14, 264, l.pkg.w - 27, 20),
            "MANIFESTO",
            MUTED,
            Mono
        );
        tx!(
            r(l.app.x + 14, 264, l.app.w - 27, 20),
            "APLICATIVOS",
            MUTED,
            Mono
        );
        bx!(l.apps, WELL, LINE, 6);
        if data.no_apps {
            tx!(
                r(l.apps.x + 9, l.apps.y + 11, l.apps.w - 18, 20),
                "Nenhum aplicativo declarado.",
                MUTED,
                Small
            );
        }
    }
    bx!(l.bar, LINE, LINE, 0);
    if data.phase == Phase::Inspect && data.pulse > 0 {
        let x = (l.bar.w - 87) * (data.pulse as i32) / 1024;
        bx!(r(l.bar.x + x, l.bar.y, 87, 4), WHITE, WHITE, 0);
    } else if matches!(data.phase, Phase::Extract | Phase::Complete) {
        bx!(
            r(l.bar.x, l.bar.y, l.bar.w * data.progress as i32 / 1024, 4),
            WHITE,
            WHITE,
            0
        );
    }
    tx!(
        r(x, l.h - 39, l.hero.w.min(320), 20),
        "LOCAL · SEM EXECUÇÃO AUTOMÁTICA",
        OFF,
        Mono
    );
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_deduplicates_keeps_order_and_reindexes_after_removal() {
        let mut q = Queue::default();
        assert_eq!(q.insert("a.appx".into()), Some(0));
        assert_eq!(q.insert("a.appx".into()), Some(0));
        let i = q.insert("b.msix".into()).unwrap();
        q.select(i);
        q.state(EntryState::Ready);
        assert_eq!(q.remove(0).unwrap().path, PathBuf::from("a.appx"));
        assert_eq!(q.selected, Some(0));
        assert_eq!(q.current().unwrap().state, EntryState::Ready);
        q.remove(0);
        assert_eq!(q.selected, None);
    }
    #[test]
    fn no_queue_overflow_and_only_package_extensions() {
        let mut q = Queue::default();
        for i in 0..MAX_QUEUE {
            assert!(q.insert(format!("{i}.msix").into()).is_some());
        }
        assert_eq!(q.insert("another.appx".into()), None);
        assert!(is_package(Path::new("X.APPXBUNDLE")));
        assert!(!is_package(Path::new("X.msix.exe")));
    }
    #[test]
    fn responsive_geometry_fits_small_to_large() {
        for (w, h) in [(826, 596), (1024, 690), (1440, 960)] {
            let l = Layout::new(w, h);
            for r in [
                l.hero, l.pkg, l.app, l.queue, l.open, l.info, l.apps, l.detail, l.bar, l.error,
                l.launch, l.shortcut, l.folder,
            ] {
                assert!(
                    r.x >= 0 && r.y >= 0 && r.w > 0 && r.h > 0 && r.x + r.w <= w && r.y + r.h <= h,
                    "{r:?}"
                );
            }
            assert!(l.pkg.x + l.pkg.w < l.app.x);
            assert!(l.queue.y + l.queue.h < l.queue_remove.y);
            assert!(l.apps.y + l.apps.h <= l.detail.y);
        }
    }
}
