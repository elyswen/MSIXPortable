pub mod motion;
pub mod store;
pub mod workbench;
use roxmltree::{Document, Node};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use tempfile::{Builder, NamedTempFile};
use zip::ZipArchive;

type Result<T> = std::result::Result<T, String>;
const TOTAL: u64 = 8 * 1024 * 1024 * 1024;
const ONE: u64 = 4 * 1024 * 1024 * 1024;
const XML: u64 = 2 * 1024 * 1024;
const ENTRIES: usize = 30_000;
const INPUT: u64 = 12 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X64,
    X86,
    Arm64,
}
impl Arch {
    pub fn label(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
            Self::Arm64 => "arm64",
        }
    }
    fn rank(self, value: &str) -> Option<u8> {
        let v = value.to_ascii_lowercase();
        if v == self.label() {
            return Some(3);
        }
        if v == "neutral" {
            return Some(2);
        }
        if self == Self::X64 && v == "x86" {
            return Some(1);
        }
        None
    }
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub name: String,
    pub executable: String,
    pub why: Option<String>,
}
#[derive(Debug)]
pub struct Info {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub arch: String,
    pub source: String,
    pub apps: Vec<AppEntry>,
    pub dependencies: Vec<String>,
    pub skipped_resources: usize,
    pub expanded: u64,
}
pub struct Prepared {
    pub info: Info,
    archive: ZipArchive<File>,
    entries: Vec<Entry>,
    _nested: Option<NamedTempFile>,
}
#[derive(Debug)]
struct Entry {
    index: usize,
    path: String,
    dir: bool,
    bytes: u64,
}
#[derive(Clone)]
pub struct Extracted {
    pub dir: PathBuf,
    pub apps: Vec<Option<PathBuf>>,
    pub problems: Vec<Option<String>>,
}

fn ioe(err: io::Error) -> String {
    err.to_string()
}
fn zerr(err: zip::result::ZipError) -> String {
    format!("Não consegui ler o pacote: {err}")
}
fn is_exe(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".exe")
}

fn rel(input: &str) -> Result<String> {
    let s = input.replace('\\', "/");
    if s.chars().count() > 500 || s.is_empty() {
        return Err("Caminho vazio ou muito longo no pacote.".into());
    }
    for part in s.split('/') {
        let base = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_uppercase();
        let port = |p: &str| {
            base.strip_prefix(p)
                .is_some_and(|x| x.chars().count() == 1 && "0123456789¹²³".contains(x))
        };
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.chars().count() > 150
            || part.contains('~')
            || part
                .chars()
                .any(|c| c.is_control() || "<>:\"|?*".contains(c))
            || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str())
            || port("COM")
            || port("LPT")
        {
            return Err(format!("Caminho não permitido no pacote: {input:?}"));
        }
    }
    Ok(s)
}
fn os_path(root: &Path, safe: &str) -> PathBuf {
    let mut result = root.to_path_buf();
    result.extend(safe.split('/'));
    result
}
fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name)
        .map(|a| a.value())
}
fn child<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}
fn compact(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(max)
        .collect()
}
fn xml_text(bytes: Vec<u8>) -> Result<String> {
    if bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]) {
        let little = bytes[0] == 255;
        if bytes.len() % 2 != 0 {
            return Err("Manifesto UTF-16 incompleto.".into());
        }
        let words: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|x| {
                if little {
                    u16::from_le_bytes([x[0], x[1]])
                } else {
                    u16::from_be_bytes([x[0], x[1]])
                }
            })
            .collect();
        String::from_utf16(&words).map_err(|_| "Manifesto UTF-16 inválido.".into())
    } else {
        String::from_utf8(bytes)
            .map(|s| s.trim_start_matches('\u{feff}').to_string())
            .map_err(|_| "Manifesto fora de UTF-8/UTF-16.".into())
    }
}
fn parse_xml(s: &str) -> Result<Document<'_>> {
    Document::parse_with_options(
        s,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 50_000,
        },
    )
    .map_err(|e| format!("Manifesto inválido: {e}"))
}
fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}
fn read_at(file: &mut File, at: u64, data: &mut [u8]) -> Result<()> {
    file.seek(SeekFrom::Start(at)).map_err(ioe)?;
    file.read_exact(data).map_err(ioe)
}
fn open_zip(mut file: File) -> Result<ZipArchive<File>> {
    // Bound ZIP directory metadata before passing it to the library, which indexes it in memory.
    let total = file.metadata().map_err(ioe)?.len();
    if !(22..=INPUT).contains(&total) {
        return Err("Tamanho de arquivo fora do limite.".into());
    }
    let invalid = "Estrutura ZIP inválida ou não suportada.";
    let length = total.min(65557) as usize;
    let start = total - length as u64;
    let mut end = vec![0; length];
    read_at(&mut file, start, &mut end)?;
    let idx = (0..=length - 22)
        .rev()
        .find(|&i| {
            &end[i..i + 4] == b"PK\x05\x06" && i + 22 + u16_at(&end, i + 20) as usize == length
        })
        .ok_or(invalid)?;
    let pos = start + idx as u64;
    let e = &end[idx..];
    if u16_at(e, 4) != 0 || u16_at(e, 6) != 0 || u16_at(e, 8) != u16_at(e, 10) {
        return Err(invalid.into());
    }
    let mut count = u64::from(u16_at(e, 10));
    let mut size = u64::from(u32_at(e, 12));
    let mut offset = u64::from(u32_at(e, 16));
    let mut boundary = pos;
    let mut locator = [0; 20];
    if pos >= 20 {
        read_at(&mut file, pos - 20, &mut locator)?;
    }
    if &locator[..4] == b"PK\x06\x07" {
        let z = u64_at(&locator, 8);
        if u32_at(&locator, 4) != 0
            || u32_at(&locator, 16) != 1
            || z.checked_add(56).is_none_or(|n| n > pos - 20)
        {
            return Err(invalid.into());
        }
        let mut head = [0; 56];
        read_at(&mut file, z, &mut head)?;
        if &head[..4] != b"PK\x06\x06"
            || u64_at(&head, 4) != 44
            || z + 56 != pos - 20
            || u32_at(&head, 16) != 0
            || u32_at(&head, 20) != 0
            || u64_at(&head, 24) != u64_at(&head, 32)
        {
            return Err(invalid.into());
        }
        count = u64_at(&head, 32);
        size = u64_at(&head, 40);
        offset = u64_at(&head, 48);
        boundary = z;
    }
    if !(1..=ENTRIES as u64).contains(&count)
        || !(count * 46..=32 * 1024 * 1024).contains(&size)
        || offset.checked_add(size) != Some(boundary)
    {
        return Err(invalid.into());
    }
    let mut cd = vec![0; size as usize];
    read_at(&mut file, offset, &mut cd)?;
    let mut at = 0usize;
    let mut names = HashSet::new();
    for _ in 0..count {
        if at + 46 > cd.len() || &cd[at..at + 4] != b"PK\x01\x02" || u16_at(&cd, at + 34) != 0 {
            return Err(invalid.into());
        }
        let name = u16_at(&cd, at + 28) as usize;
        let extra = u16_at(&cd, at + 30) as usize;
        let comment = u16_at(&cd, at + 32) as usize;
        let begin = at + 46;
        at = begin + name + extra + comment;
        if at > cd.len() || !(1..=2048).contains(&name) || !names.insert(&cd[begin..begin + name]) {
            return Err("Nomes repetidos ou entradas inválidas no índice do pacote.".into());
        }
    }
    if at != cd.len() {
        return Err(invalid.into());
    }
    // Probe again using the decompression library and require the same index.
    let zip = ZipArchive::new(file).map_err(zerr)?;
    if zip.offset() != 0 || zip.len() != count as usize || zip.central_directory_start() != offset {
        return Err(invalid.into());
    }
    Ok(zip)
}
fn scan(zip: &mut ZipArchive<File>, max_file: u64, budget: u64) -> Result<Vec<Entry>> {
    if zip.is_empty() || zip.len() > ENTRIES {
        return Err("Número de itens do pacote fora do limite.".into());
    }
    let mut paths = HashMap::<String, (String, bool)>::new();
    let mut exact = HashSet::new();
    let mut total = 0u64;
    let mut out = Vec::new();
    for index in 0..zip.len() {
        let e = zip.by_index_raw(index).map_err(zerr)?;
        let raw = e.name();
        let dir = raw.ends_with('/') || raw.ends_with('\\');
        let path = rel(if dir { &raw[..raw.len() - 1] } else { raw })?;
        let key = path.to_uppercase();
        if !exact.insert(key) {
            return Err(format!("Caminho duplicado no pacote: {path}"));
        }
        if let Some(mode) = e.unix_mode() {
            let kind = mode & 0o170000;
            if !(kind == 0 || (!dir && kind == 0o100000) || (dir && kind == 0o040000)) {
                return Err(
                    "O pacote contém um link ou outro tipo de arquivo não permitido.".into(),
                );
            }
        }
        let mut end = 0;
        for (i, part) in path.split('/').enumerate() {
            end += part.len() + usize::from(i > 0);
            let prefix = &path[..end];
            let directory = end != path.len() || dir;
            let prev = paths
                .entry(prefix.to_uppercase())
                .or_insert((prefix.to_string(), directory));
            if prev.0 != prefix || prev.1 != directory {
                return Err(format!("Conflito de caminhos: {path}"));
            }
        }
        let sz = e.size();
        if sz > max_file || (dir && sz > 0) {
            return Err(format!("Tamanho inválido: {path}"));
        }
        total = total
            .checked_add(sz)
            .filter(|n| *n <= budget)
            .ok_or("O pacote excede o limite de extração.")?;
        out.push(Entry {
            index,
            path,
            dir,
            bytes: sz,
        });
    }
    Ok(out)
}
fn find<'a>(entries: &'a [Entry], name: &str) -> Option<&'a Entry> {
    entries
        .iter()
        .find(|e| !e.dir && e.path.eq_ignore_ascii_case(name))
}
fn copy_entry(zip: &mut ZipArchive<File>, e: &Entry, out: &mut impl Write) -> Result<()> {
    let f = zip.by_index(e.index).map_err(zerr)?;
    if io::copy(&mut f.take(e.bytes + 1), out).map_err(ioe)? != e.bytes {
        return Err(format!("Tamanho real diferente do declarado: {}", e.path));
    }
    Ok(())
}
fn manifest(zip: &mut ZipArchive<File>, entries: &[Entry], name: &str) -> Result<String> {
    let e = find(entries, name).ok_or_else(|| format!("{name} não está no pacote."))?;
    if e.bytes > XML {
        return Err("Manifesto maior que 2 MiB.".into());
    }
    let mut bytes = Vec::with_capacity(e.bytes as usize);
    copy_entry(zip, e, &mut bytes)?;
    xml_text(bytes)
}
fn extension(s: &str) -> String {
    Path::new(s)
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
fn app_type(app: Node<'_, '_>) -> Option<String> {
    let exe = attr(app, "Executable").unwrap_or("");
    if exe.is_empty() || !is_exe(exe) {
        return Some("Sem executável Win32 declarado.".into());
    }
    if attr(app, "TrustLevel").is_some_and(|x| !x.eq_ignore_ascii_case("mediumIL"))
        || attr(app, "HostId").is_some()
        || attr(app, "Parameters").is_some()
    {
        return Some(
            "Este app declara ativação, parâmetros ou isolamento que exigem instalação oficial."
                .into(),
        );
    }
    let runtime = attr(app, "RuntimeBehavior");
    let entry = attr(app, "EntryPoint");
    let desktop = match runtime {
        Some(x) => {
            (x.eq_ignore_ascii_case("win32App") || x.eq_ignore_ascii_case("packagedClassicApp"))
                && attr(app, "TrustLevel").is_some_and(|y| y.eq_ignore_ascii_case("mediumIL"))
                && entry.is_none_or(|y| y.eq_ignore_ascii_case("Windows.FullTrustApplication"))
        }
        None => entry.is_some_and(|x| x.eq_ignore_ascii_case("Windows.FullTrustApplication")),
    };
    if desktop {
        None
    } else {
        Some("Não declara um app desktop compatível. Pode precisar da identidade do pacote (UWP/MSIX).".into())
    }
}

/// Called for files fetched without a useful extension. Does not imply signature validation.
pub fn classify_package(path: &Path) -> Result<&'static str> {
    let mut zip = open_zip(File::open(path).map_err(ioe)?)?;
    let entries = scan(&mut zip, ONE, TOTAL)?;
    if find(&entries, "AppxMetadata/AppxBundleManifest.xml").is_some() {
        Ok("msixbundle")
    } else if find(&entries, "AppxManifest.xml").is_some() {
        Ok("msix")
    } else {
        Err("O download não contém manifesto MSIX/APPX.".into())
    }
}
pub fn mark_download(path: &Path) -> Result<()> {
    mark(path)
}

pub fn prepare(path: &Path, scratch: &Path, native: Arch) -> Result<Prepared> {
    let source = path
        .file_name()
        .and_then(|x| x.to_str())
        .ok_or("Nome de pacote inválido.")?;
    let ext = extension(source);
    if !["msix", "appx", "msixbundle", "appxbundle"].contains(&ext.as_str()) {
        return Err("Escolha um .msix, .appx, .msixbundle ou .appxbundle local.".into());
    }
    let meta = path.metadata().map_err(ioe)?;
    if !meta.is_file() || meta.len() > INPUT {
        return Err("Escolha um arquivo local de até 12 GiB.".into());
    }
    let mut archive = open_zip(File::open(path).map_err(ioe)?)?;
    let mut nested = None;
    let mut skipped_resources = 0;
    let mut selected_arch = None;
    if ext.ends_with("bundle") {
        let outer = scan(&mut archive, ONE, INPUT)?;
        let xml = manifest(&mut archive, &outer, "AppxMetadata/AppxBundleManifest.xml")?;
        let doc = parse_xml(&xml)?;
        if doc.root_element().tag_name().name() != "Bundle" {
            return Err("Manifesto de bundle inválido.".into());
        }
        let list = child(doc.root_element(), "Packages").ok_or("Bundle sem lista de pacotes.")?;
        let mut candidates = Vec::new();
        for node in list
            .children()
            .filter(|x| x.is_element() && x.tag_name().name() == "Package")
        {
            if attr(node, "Type").is_some_and(|x| x.eq_ignore_ascii_case("resource")) {
                skipped_resources += 1;
                continue;
            }
            if !attr(node, "Type").is_some_and(|x| {
                x.eq_ignore_ascii_case("application") || x.eq_ignore_ascii_case("app")
            }) {
                continue;
            }
            if attr(node, "IsStub").is_some_and(|x| x.eq_ignore_ascii_case("true") || x == "1") {
                continue;
            }
            let declared = attr(node, "Architecture").unwrap_or("neutral");
            let Some(rank) = native.rank(declared) else {
                continue;
            };
            let name =
                rel(attr(node, "FileName").ok_or("Bundle não informa o nome do pacote interno.")?)?;
            if !["appx", "msix"].contains(&extension(&name).as_str()) {
                return Err("Formato interno do bundle não suportado.".into());
            }
            let e = find(&outer,&name).ok_or("Pacote interno não está no bundle. Bundles que referenciam arquivos externos não são aceitos.")?;
            candidates.push((rank, e, declared.to_ascii_lowercase()));
        }
        candidates.sort_by_key(|x| std::cmp::Reverse(x.0));
        let (rank, e, arch) = candidates.first().ok_or_else(|| {
            format!(
                "Nenhum pacote de aplicativo compatível com {}.",
                native.label()
            )
        })?;
        if candidates.get(1).is_some_and(|x| &x.0 == rank) {
            return Err("Há mais de um pacote da arquitetura escolhida no bundle.".into());
        }
        selected_arch = Some(arch.clone());
        let mut tmp = NamedTempFile::new_in(scratch).map_err(ioe)?;
        copy_entry(&mut archive, e, &mut tmp)?;
        tmp.as_file_mut().flush().map_err(ioe)?;
        archive = open_zip(tmp.reopen().map_err(ioe)?)?;
        nested = Some(tmp);
    }
    let entries = scan(&mut archive, ONE, TOTAL)?;
    let xml = manifest(&mut archive, &entries, "AppxManifest.xml")?;
    let doc = parse_xml(&xml)?;
    let root = doc.root_element();
    if root.tag_name().name() != "Package" {
        return Err("AppxManifest.xml não descreve um pacote.".into());
    }
    let identity = child(root, "Identity").ok_or("Manifesto não informa a identidade.")?;
    let arch = attr(identity, "ProcessorArchitecture")
        .unwrap_or("neutral")
        .to_ascii_lowercase();
    if native.rank(&arch).is_none() {
        return Err(format!(
            "Pacote {arch} incompatível com {}.",
            native.label()
        ));
    }
    if selected_arch.is_some_and(|a| a != arch) {
        return Err("Arquitetura do pacote e do bundle não confere.".into());
    }
    let name = compact(attr(identity, "Name").ok_or("Pacote sem nome.")?, 120);
    let version = compact(attr(identity, "Version").unwrap_or("não informada"), 40);
    let publisher = compact(attr(identity, "Publisher").unwrap_or("não informado"), 200);
    let mut apps = Vec::new();
    if let Some(list) = child(root, "Applications") {
        for node in list
            .children()
            .filter(|x| x.is_element() && x.tag_name().name() == "Application")
        {
            if apps.len() == 128 {
                return Err("O manifesto declara aplicativos demais.".into());
            }
            let id = attr(node, "Id").unwrap_or("Aplicativo");
            let disp = child(node, "VisualElements")
                .and_then(|x| attr(x, "DisplayName"))
                .filter(|s| !s.starts_with("ms-resource:"))
                .unwrap_or(id);
            let raw = attr(node, "Executable").unwrap_or("");
            let mut why = app_type(node);
            let executable = if raw.is_empty() {
                String::new()
            } else {
                let safe = rel(raw)?;
                if let Some(file) = find(&entries, &safe) {
                    file.path.clone()
                } else {
                    why = Some("O executável declarado não está dentro do pacote.".into());
                    safe
                }
            };
            apps.push(AppEntry {
                name: compact(disp, 100),
                executable,
                why,
            });
        }
    }
    let dependencies = child(root, "Dependencies")
        .into_iter()
        .flat_map(|x| x.children())
        .filter(|x| x.is_element() && x.tag_name().name().ends_with("Dependency"))
        .take(12)
        .map(|x| compact(attr(x, "Name").unwrap_or(x.tag_name().name()), 100))
        .collect();
    let expanded = entries.iter().map(|e| e.bytes).sum();
    let info = Info {
        name,
        version,
        publisher,
        arch,
        source: compact(source, 180),
        apps,
        dependencies,
        skipped_resources,
        expanded,
    };
    Ok(Prepared {
        info,
        archive,
        entries,
        _nested: nested,
    })
}

fn safe_prefix(s: &str) -> String {
    let f: String = s
        .chars()
        .take(50)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("msix-{f}-")
}
#[cfg(windows)]
fn mark(file: &Path) -> Result<()> {
    let mut stream = file.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    fs::write(PathBuf::from(stream), b"[ZoneTransfer]\r\nZoneId=3\r\n").map_err(|e| {
        format!("Não consegui aplicar a marca de segurança (destino NTFS necessário): {e}")
    })
}
#[cfg(not(windows))]
fn mark(_: &Path) -> Result<()> {
    Ok(())
}

pub fn supported_pe(path: &Path, native: Arch) -> Result<()> {
    let bad = |_| "Não deu para ler o executável como um programa do Windows.".to_string();
    let metadata = fs::symlink_metadata(path).map_err(ioe)?;
    if !metadata.is_file() {
        return Err("O executável não é um arquivo regular.".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err("O executável é um redirecionamento.".into());
        }
    }
    let mut f = File::open(path).map_err(ioe)?;
    let mut dos = [0u8; 64];
    f.read_exact(&mut dos).map_err(bad)?;
    if &dos[..2] != b"MZ" {
        return Err("Arquivo não é um executável PE.".into());
    }
    let off = u64::from(u32::from_le_bytes(dos[60..64].try_into().unwrap()));
    if !(64..=4_194_304).contains(&off) {
        return Err("Cabeçalho PE fora do limite.".into());
    }
    f.seek(SeekFrom::Start(off)).map_err(bad)?;
    let mut pe = [0u8; 94];
    f.read_exact(&mut pe).map_err(bad)?;
    let machine = u16::from_le_bytes([pe[4], pe[5]]);
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    let magic = u16_at(&pe, 24);
    let subsystem = u16_at(&pe, 92);
    if &pe[..4] != b"PE\0\0"
        || flags & 2 == 0
        || !matches!(subsystem, 2 | 3)
        || u16_at(&pe, 20) < 70
        || flags & (0x2000 | 0x1000) != 0
        || !matches!(
            (machine, magic),
            (0x14c, 0x10b) | (0x8664, 0x20b) | (0xaa64, 0x20b)
        )
    {
        return Err("Não é um executável Win32 comum (DLL ou formato inválido).".into());
    }
    let code = match machine {
        0x14c => "x86",
        0x8664 => "x64",
        _ => "arm64",
    };
    if native.rank(code).is_none() {
        return Err(format!(
            "Executável {code} incompatível com {}.",
            native.label()
        ));
    }
    Ok(())
}

/// Counts only bytes successfully written. UI consumers can poll without queuing updates.
#[derive(Default)]
pub struct Progress {
    bytes: std::sync::atomic::AtomicU64,
    entries: std::sync::atomic::AtomicUsize,
}
impl Progress {
    pub fn snapshot(&self) -> (u64, usize) {
        use std::sync::atomic::Ordering::Relaxed;
        (self.bytes.load(Relaxed), self.entries.load(Relaxed))
    }
}
struct Meter<'a, W>(&'a mut W, &'a Progress);
impl<W: Write> Write for Meter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let accepted = self.0.write(bytes)?;
        self.1
            .bytes
            .fetch_add(accepted as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(accepted)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
impl Prepared {
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }
    pub fn extract(&mut self, root: &Path, native: Arch) -> Result<Extracted> {
        self.extract_metered(root, native, &Progress::default())
    }
    pub fn extract_metered(
        &mut self,
        root: &Path,
        native: Arch,
        progress: &Progress,
    ) -> Result<Extracted> {
        let dir = Builder::new()
            .prefix(&safe_prefix(&self.info.name))
            .tempdir_in(root)
            .map_err(ioe)?;
        // Create each directory exactly once, rejecting file-system aliases rather than coalescing them.
        let mut dirs = HashSet::new();
        for e in &self.entries {
            let parts: Vec<&str> = e.path.split('/').collect();
            let end = if e.dir { parts.len() } else { parts.len() - 1 };
            for count in 1..=end {
                let rel = parts[..count].join("/");
                if dirs.insert(rel.clone()) {
                    fs::create_dir(os_path(dir.path(), &rel)).map_err(ioe)?;
                }
            }
            if e.dir {
                progress
                    .entries
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                continue;
            }
            let file = os_path(dir.path(), &e.path);
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file)
                .map_err(ioe)?;
            copy_entry(&mut self.archive, e, &mut Meter(&mut out, progress))?;
            out.flush().map_err(ioe)?;
            drop(out);
            mark(&file)?;
            progress
                .entries
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let mut apps = Vec::new();
        let mut problems = Vec::new();
        for a in &self.info.apps {
            let path = os_path(dir.path(), &a.executable);
            let problem = a.why.clone().or_else(|| supported_pe(&path, native).err());
            apps.push(if problem.is_none() { Some(path) } else { None });
            problems.push(problem);
        }
        let from = dir.path().to_path_buf();
        let final_dir = dir.keep();
        for a in apps.iter_mut().flatten() {
            let relative = a.strip_prefix(&from).expect("path stays inside staging");
            *a = final_dir.join(relative);
        }
        Ok(Extracted {
            dir: final_dir,
            apps,
            problems,
        })
    }
}
