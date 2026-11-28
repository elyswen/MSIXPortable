use msix_portatil::{prepare, Arch};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};
use tempfile::tempdir;
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

fn zip(path: &Path, entries: &[(&str, Vec<u8>)]) {
    let mut z = ZipWriter::new(File::create(path).unwrap());
    for (name, bytes) in entries {
        z.start_file(
            *name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap();
}
fn xml(arch: &str, apps: &str) -> Vec<u8> {
    format!(r#"<?xml version="1.0"?><Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap10="http://schemas.microsoft.com/appx/manifest/uap/windows10/10"><Identity Name="Br.Msix.Teste" Version="1.2.3.0" Publisher="CN=Teste" ProcessorArchitecture="{arch}"/><Dependencies><PackageDependency Name="Exemplo.Runtime"/></Dependencies><Applications>{apps}</Applications></Package>"#).into_bytes()
}
const WIN32: &str = r#"<Application Id="Principal" Executable="bin\App.exe" EntryPoint="Windows.FullTrustApplication"/>"#;
const UWP: &str =
    r#"<Application Id="Incompatível" Executable="bin\App.exe" EntryPoint="Teste.UWP"/>"#;
fn pe(machine: u16) -> Vec<u8> {
    let mut data = vec![0; 158];
    data[0..2].copy_from_slice(b"MZ");
    data[60] = 64;
    data[64..68].copy_from_slice(b"PE\0\0");
    data[68..70].copy_from_slice(&machine.to_le_bytes());
    data[84] = 90;
    data[86] = 2;
    data[156] = 2;
    data[88] = 0x0b;
    data[89] = if machine == 0x14c { 1 } else { 2 };
    data
}
fn why(p: &Path, base: &Path) -> String {
    match prepare(p, base, Arch::X64) {
        Ok(_) => panic!("estrutura inválida aceita"),
        Err(e) => e,
    }
}
#[test]
fn extracts_two_copies_and_preserves_original_folders() {
    let d = tempdir().unwrap();
    let p = d.path().join("Simples.msix");
    zip(
        &p,
        &[
            ("AppxManifest.xml", xml("x64", &(WIN32.to_string() + UWP))),
            ("bin/App.exe", pe(0x8664)),
            ("assets/áudio.txt", b"demo".to_vec()),
        ],
    );
    let mut parsed = prepare(&p, d.path(), Arch::X64).unwrap();
    assert_eq!(parsed.info.dependencies, ["Exemplo.Runtime"]);
    let a = parsed.extract(d.path(), Arch::X64).unwrap();
    assert!(a.apps[0].is_some() && a.apps[1].is_none());
    assert!(a.problems[1].as_ref().unwrap().contains("UWP"));
    fs::write(a.dir.join("mantenha.txt"), b"pessoal").unwrap();
    let b = parsed.extract(d.path(), Arch::X64).unwrap();
    assert_ne!(a.dir, b.dir);
    assert_eq!(fs::read(a.dir.join("mantenha.txt")).unwrap(), b"pessoal");
    assert_eq!(fs::read(b.dir.join("assets/áudio.txt")).unwrap(), b"demo");
}
#[test]
fn bundle_uses_manifest_not_filename_and_skips_stubs_and_resources() {
    let d = tempdir().unwrap();
    let p = d.path().join("pacote.msixbundle");
    let x64 = d.path().join("foo.msix");
    let x86 = d.path().join("looks-x64.appx");
    zip(
        &x64,
        &[
            ("AppxManifest.xml", xml("x64", WIN32)),
            ("bin/App.exe", pe(0x8664)),
        ],
    );
    zip(
        &x86,
        &[
            ("AppxManifest.xml", xml("x86", WIN32)),
            ("bin/App.exe", pe(0x14c)),
        ],
    );
    let xd = fs::read(&x64).unwrap();
    let ed = fs::read(&x86).unwrap();
    let m = r#"<Bundle xmlns="http://schemas.microsoft.com/appx/2013/bundle"><Packages><Package Type="application" Architecture="x86" FileName="looks-x64.appx"/><Package Type="resource" Architecture="x64" FileName="pt-br.msix"/><Package Type="application" Architecture="x64" FileName="stub.msix" IsStub="true"/><Package Type="application" Architecture="x64" FileName="foo.msix"/></Packages></Bundle>"#;
    zip(
        &p,
        &[
            ("AppxMetadata/AppxBundleManifest.xml", m.as_bytes().to_vec()),
            ("foo.msix", xd),
            ("looks-x64.appx", ed),
        ],
    );
    let mut a = prepare(&p, d.path(), Arch::X64).unwrap();
    assert_eq!(a.info.arch, "x64");
    assert_eq!(a.info.skipped_resources, 1);
    assert!(a.extract(d.path(), Arch::X64).unwrap().apps[0].is_some());
    assert_eq!(prepare(&p, d.path(), Arch::X86).unwrap().info.arch, "x86");
    assert!(prepare(&p, d.path(), Arch::Arm64).is_err());
}
#[test]
fn rejects_ambiguous_or_reserved_paths() {
    let d = tempdir().unwrap();
    for row in [
        vec!["../fora.txt"],
        vec!["d\\..\\fora.txt"],
        vec!["C:/out.txt"],
        vec!["CON.txt"],
        vec!["dir/COM¹.log"],
        vec!["NUL /x.txt"],
        vec!["normal:stream"],
        vec!["dir./foo"],
        vec!["x", "x/child"],
        vec!["Foo/bar", "foo/bee"],
        vec!["a.dll", "A.DLL"],
    ] {
        let p = d.path().join("bad.msix");
        let mut files = vec![("AppxManifest.xml", xml("x64", WIN32))];
        files.extend(row.into_iter().map(|x| (x, b"x".to_vec())));
        zip(&p, &files);
        assert!(!why(&p, d.path()).is_empty());
    }
}
#[test]
fn rejects_symlink_and_incorrect_directory_bounds() {
    let d = tempdir().unwrap();
    let p = d.path().join("test.appx");
    let mut z = ZipWriter::new(File::create(&p).unwrap());
    z.start_file("AppxManifest.xml", SimpleFileOptions::default())
        .unwrap();
    z.write_all(&xml("x64", WIN32)).unwrap();
    z.add_symlink("link", "x", SimpleFileOptions::default())
        .unwrap();
    z.finish().unwrap();
    assert!(why(&p, d.path()).contains("link"));
    let mut bytes = fs::read(&p).unwrap();
    bytes.pop();
    fs::write(&p, bytes).unwrap();
    assert!(why(&p, d.path()).contains("ZIP"));
}
#[test]
fn rejects_unsupported_exec_and_missing_dependencies_are_not_installed() {
    let d = tempdir().unwrap();
    let p = d.path().join("too.appx");
    zip(
        &p,
        &[
            ("AppxManifest.xml", xml("x64", WIN32)),
            ("bin/App.exe", pe(0xaa64)),
        ],
    );
    let mut parsed = prepare(&p, d.path(), Arch::X64).unwrap();
    let out = parsed.extract(d.path(), Arch::X64).unwrap();
    assert!(out.apps[0].is_none());
    assert!(out.problems[0].as_ref().unwrap().contains("arm64"));
}
#[test]
fn refuses_dtd_and_invalid_manifest_executable() {
    let d = tempdir().unwrap();
    let p = d.path().join("xml.appx");
    zip(
        &p,
        &[(
            "AppxManifest.xml",
            b"<!DOCTYPE Package [<!ENTITY bad 'x'>]><Package/>".to_vec(),
        )],
    );
    assert!(why(&p, d.path()).contains("Manifesto"));
    zip(
        &p,
        &[(
            "AppxManifest.xml",
            xml(
                "x64",
                r#"<Application Id="X" Executable="..\mal.exe" EntryPoint="Windows.FullTrustApplication"/>"#,
            ),
        )],
    );
    assert!(why(&p, d.path()).contains("Caminho"));
}

#[test]
fn real_compiled_win32_fixture_when_provided() {
    let Some(input) = std::env::var_os("MSIX_FIXTURE") else {
        return;
    };
    let d = tempdir().unwrap();
    let mut package = prepare(Path::new(&input), d.path(), Arch::X64).unwrap();
    let output = package.extract(d.path(), Arch::X64).unwrap();
    assert_eq!(package.info.arch, "x64");
    assert!(output.apps[0].is_some());
    assert!(output.apps[1].is_none());
    assert_eq!(
        fs::read(output.dir.join("arquivo-sintetico.txt")).unwrap(),
        b"conteudo de teste"
    );
    #[cfg(windows)]
    {
        let mut origin = output.apps[0].as_ref().unwrap().as_os_str().to_os_string();
        origin.push(":Zone.Identifier");
        assert!(fs::read_to_string(std::path::PathBuf::from(origin))
            .unwrap()
            .contains("ZoneId=3"));
    }
}

#[test]
fn progress_reports_written_bytes_and_completed_entries() {
    use msix_portatil::Progress;
    let d = tempdir().unwrap();
    let p = d.path().join("progresso.msix");
    let manifest = xml("x64", WIN32);
    let payload = pe(0x8664);
    let expected = (manifest.len() + payload.len() + 65432) as u64;
    zip(
        &p,
        &[
            ("AppxManifest.xml", manifest),
            ("bin/App.exe", payload),
            ("texto.txt", vec![2; 65432]),
        ],
    );
    let mut package = prepare(&p, d.path(), Arch::X64).unwrap();
    let monitor = Progress::default();
    assert_eq!(monitor.snapshot(), (0, 0));
    assert_eq!(package.info.expanded, expected);
    assert_eq!(package.entry_count(), 3);
    package
        .extract_metered(d.path(), Arch::X64, &monitor)
        .unwrap();
    assert_eq!(monitor.snapshot(), (expected, 3));
}

#[test]
fn recognizes_downloaded_packages_without_trusting_extensions() {
    use msix_portatil::classify_package;
    let d = tempdir().unwrap();
    let part = d.path().join("downloading.part");
    zip(
        &part,
        &[
            ("AppxManifest.xml", xml("x64", WIN32)),
            ("bin/App.exe", pe(0x8664)),
        ],
    );
    assert_eq!(classify_package(&part).unwrap(), "msix");
    let bundle = d.path().join("other.part");
    zip(
        &bundle,
        &[
            ("AppxMetadata/AppxBundleManifest.xml", b"<Bundle/>".to_vec()),
            ("internal.msix", fs::read(&part).unwrap()),
        ],
    );
    assert_eq!(classify_package(&bundle).unwrap(), "msixbundle");
    zip(&part, &[("f.txt", b"just a zip".to_vec())]);
    assert!(classify_package(&part).is_err());
    fs::write(&part, b"<html>Not a package</html>").unwrap();
    assert!(classify_package(&part).is_err());
}
