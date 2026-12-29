use super::*;
use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    thread,
};

const INSTALLER: &[u8] = b"verified package";
const INSTALLER_NAME: &str = "OpenPlayer_2.0.1_amd64.AppImage";

fn asset(name: &str, size: usize) -> serde_json::Value {
    json!({ "name": name, "state": "uploaded", "size": size })
}

fn release(
    tag: &str,
    draft: bool,
    prerelease: bool,
    assets: Vec<serde_json::Value>,
) -> serde_json::Value {
    json!({ "tag_name": tag, "draft": draft, "prerelease": prerelease, "assets": assets })
}

fn names(version: &str, target: Target, arch: &str) -> Vec<serde_json::Value> {
    let name = target.asset_name(version, arch).unwrap();
    vec![asset(&name, 100), asset(&format!("{name}.sha256"), 100)]
}

#[cfg(windows)]
#[test]
#[ignore = "needs the local release fixture and an isolated copy of the test executable"]
fn windows_package_feed() -> Result<()> {
    let source = Source::local(&std::env::var("OPENPLAYER_TEST_UPDATE_ORIGIN")?)?;
    let update =
        check_from([2, 2, 0], Target::WindowsNsis, "x86_64", source)?.context("missing release")?;
    let expect_lite = std::env::var("OPENPLAYER_TEST_PAYLOAD")? == "lite";
    assert_eq!(update.is_lightweight(), expect_lite);
    let cache = tempfile::tempdir()?;
    let package = download(&update, cache.path())?;
    package.verify(package.path())?;
    assert_eq!(package.full_package.is_some(), expect_lite);
    eprintln!("verified {} bytes for {}", update.size_bytes(), update.name);
    package.remove()?;
    Ok(())
}

#[test]
fn windows_updates_require_a_verified_full_fallback_and_the_exact_runtime() {
    let target = Target::WindowsNsis;
    let runtime = tempfile::tempdir().unwrap();
    let dll = runtime.path().join("libmpv-2.dll");
    assert_eq!(runtime_digest(&dll), None);
    fs::write(&dll, b"expected").unwrap();
    let hash = runtime_digest(&dll).unwrap();
    let lite = format!("OpenPlayer_2.3.1_x64-update-{hash}.exe");
    let list =
        |files| serde_json::from_value::<Release>(release("v2.3.1", false, false, files)).unwrap();
    let full_names = names("2.3.1", target, "x86_64");
    let lite_names = vec![asset(&lite, 10), asset(&format!("{lite}.sha256"), 100)];
    let select = |assets| {
        latest_update(
            &[list(assets)],
            [2, 3, 0],
            2,
            target,
            "x86_64",
            &Source::GitHub,
        )
        .map(|(_, v)| v)
    };
    assert!(select(lite_names.clone()).is_none());
    let full = select(full_names.clone()).unwrap();
    let mut files = full_names;
    files.push(lite_names[0].clone());
    assert!(
        full.clone()
            .prefer_lite(&list(files.clone()), &hash)
            .full_package()
            .is_none()
    );
    files.push(lite_names[1].clone());
    let both = list(files);
    let preferred = full.clone().prefer_lite(&both, &hash);
    assert_eq!(preferred.size_bytes(), 10);
    assert_eq!(preferred.name, lite);
    let fallback = preferred.full_package().unwrap();
    assert_eq!(fallback.name, full.name);
    assert!(fallback.full_package().is_none());
    fs::write(&dll, b"tampered").unwrap();
    assert!(
        full.prefer_lite(&both, &runtime_digest(&dll).unwrap())
            .full_package()
            .is_none()
    );
}

#[test]
fn chooses_the_newest_complete_stable_package_for_the_target() {
    let target = Target::LinuxDeb;
    let arch = "x86_64";
    let releases = [
        release("v3.0.0", false, false, names("3.0.0", target, arch)),
        release("v2.0.9", true, false, names("2.0.9", target, arch)),
        release("v2.0.8", false, true, names("2.0.8", target, arch)),
        release("v2.0.07", false, false, names("2.0.7", target, arch)),
        release("v2.0.7-rc.1", false, false, names("2.0.7", target, arch)),
        release(
            "v2.0.6",
            false,
            false,
            names("2.0.6", Target::LinuxAppImage, arch),
        ),
        release(
            "v2.0.5",
            false,
            false,
            vec![asset("OpenPlayer_2.0.5_amd64.deb", 100)],
        ),
        release("v2.0.1", false, false, names("2.0.1", target, arch)),
        release("v2.0.4", false, false, names("2.0.4", target, arch)),
        release("v2.0.0", false, false, names("2.0.0", target, arch)),
        release("v1.6.10", false, false, names("1.6.10", target, arch)),
    ]
    .into_iter()
    .map(|value| serde_json::from_value::<Release>(value).unwrap());

    let (_, update) = latest_update(
        &releases.collect::<Vec<_>>(),
        [2, 0, 0],
        2,
        target,
        arch,
        &Source::GitHub,
    )
    .unwrap();
    assert_eq!(update.version, "2.0.4");
    assert_eq!(update.name, "OpenPlayer_2.0.4_amd64.deb");
}

#[test]
fn matches_each_package_and_architecture_by_exact_name() {
    let packages = [
        (Target::WindowsNsis, "x86_64", "x64-setup.exe"),
        (Target::MacDmg, "aarch64", "arm64.dmg"),
        (Target::MacDmg, "x86_64", "x64.dmg"),
        (Target::LinuxDeb, "x86_64", "amd64.deb"),
        (Target::LinuxAppImage, "x86_64", "amd64.AppImage"),
    ];
    for (target, arch, suffix) in packages {
        assert_eq!(
            target.asset_name("2.0.1", arch).unwrap(),
            format!("OpenPlayer_2.0.1_{suffix}")
        );
    }
    assert!(Target::MacDmg.asset_name("3.10.5", "x86_64").is_some());
    for version in ["4.0.0", "4.1.0", "5.0.0"] {
        assert!(Target::MacDmg.asset_name(version, "x86_64").is_none());
        assert_eq!(
            Target::MacDmg.asset_name(version, "aarch64").unwrap(),
            format!("OpenPlayer_{version}_arm64.dmg")
        );
    }
    assert!(Target::WindowsNsis.asset_name("2.0.1", "aarch64").is_none());
    assert!(Target::LinuxDeb.asset_name("2.0.1", "aarch64").is_none());
}

#[test]
fn restricts_redirects_and_test_origins() {
    assert!(
        Source::GitHub
            .allows(&Url::parse("https://release-assets.githubusercontent.com/f").unwrap())
    );
    for url in [
        "http://github.com/file",
        "https://github.com:8443/file",
        "https://github.com.evil.example/file",
        "https://api.github.com@evil.example/file",
        "https://token@github.com/file",
    ] {
        assert!(!Source::GitHub.allows(&Url::parse(url).unwrap()));
    }

    let source = Source::local("http://127.0.0.1:4444").unwrap();
    assert!(source.allows(&Url::parse("http://127.0.0.1:4444/file").unwrap()));
    assert!(!source.allows(&Url::parse("http://127.0.0.1:4445/file").unwrap()));
    assert!(Source::local("http://[::1]:4444").is_ok());
    for url in [
        "http://localhost:4444",
        "http://127.0.0.1",
        "http://127.0.0.1:4444/file",
        "https://127.0.0.1:4444",
        "http://127.0.0.1:4444?key=value",
        "http://0.0.0.0:4444",
    ] {
        assert!(Source::local(url).is_err());
    }
}

#[test]
fn verifies_download_and_rechecks_the_staged_file() {
    let (source, server) = serve_package(INSTALLER, INSTALLER.len());
    let directory = tempfile::tempdir().unwrap();
    let update = available(source);
    let mut progress = Vec::new();
    let download = download_with_progress(&update, directory.path(), |n| progress.push(n)).unwrap();
    assert_eq!(progress.last(), Some(&update.size_bytes()));
    assert!(progress.windows(2).all(|pair| pair[0] < pair[1]));
    server.join().unwrap();

    assert_eq!(download.path().file_name().unwrap(), INSTALLER_NAME);
    assert_eq!(fs::read(download.path()).unwrap(), INSTALLER);
    download.verify(download.path()).unwrap();

    fs::write(download.path(), b"modified package").unwrap();
    assert!(download.verify(download.path()).is_err());
    download.remove().unwrap();
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn streaming_progress_does_not_bypass_verification() {
    let data = vec![7; 100_000];
    let mut received = Vec::new();
    let result = verify_body(
        &mut data.as_slice(),
        &mut io::sink(),
        data.len() as u64,
        [0; 32],
        |n| received.push(n),
    );
    assert!(result.is_err());
    assert!(received.len() > 1);
    assert_eq!(received.last(), Some(&100_000));
}

#[test]
fn rejects_corrupted_or_interrupted_downloads_and_removes_partial_files() {
    let directory = tempfile::tempdir().unwrap();
    for bytes in [b"modified package".as_slice(), b"partial".as_slice()] {
        let (source, server) = serve_package(bytes, INSTALLER.len());
        assert!(download(&available(source), directory.path()).is_err());
        server.join().unwrap();
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}

#[test]
fn reports_an_offline_feed_as_an_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let source = Source::local(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    // Reserve the port so a parallel release fixture cannot claim it between
    // bind and connect. Disconnect without sending an HTTP response.
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        drop(stream);
    });
    assert!(check_from([2, 0, 0], Target::LinuxAppImage, "x86_64", source).is_err());
    server.join().unwrap();
}

#[test]
fn checksum_requires_the_exact_filename_and_a_single_sha256() {
    let digest = hex::encode(Sha256::digest(INSTALLER));
    for invalid in [
        format!("{digest}  wrong.AppImage\n"),
        format!("{digest}  {INSTALLER_NAME}\n{digest}  other.AppImage\n"),
        format!("xx  {INSTALLER_NAME}\n"),
        format!("{digest}  /tmp/{INSTALLER_NAME}\n"),
    ] {
        assert!(parse_checksum(invalid.as_bytes(), INSTALLER_NAME).is_err());
    }
    assert!(
        parse_checksum(
            format!("{digest} *{INSTALLER_NAME}\r\n").as_bytes(),
            INSTALLER_NAME
        )
        .is_ok()
    );
}

fn available(source: Source) -> Update {
    check_from([2, 0, 0], Target::LinuxAppImage, "x86_64", source)
        .unwrap()
        .unwrap()
}

fn serve_package(bytes: &'static [u8], content_length: usize) -> (Source, thread::JoinHandle<()>) {
    serve_version("2.0.1", INSTALLER_NAME, bytes, content_length)
}

fn serve_version(
    version: &'static str,
    name: &'static str,
    bytes: &'static [u8],
    content_length: usize,
) -> (Source, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let source = Source::local(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let thread = thread::spawn(move || {
        let digest = hex::encode(Sha256::digest(INSTALLER));
        let checksum = format!("{digest}  {name}\n");
        let checksum_name = format!("{name}.sha256");
        let release_list = serde_json::to_vec(&vec![release(
            &format!("v{version}"),
            false,
            false,
            vec![
                asset(name, INSTALLER.len()),
                asset(&checksum_name, checksum.len()),
            ],
        )])
        .unwrap();
        let expected_responses = [
            (
                format!("/{RELEASE_PATH}?per_page=100&page=1"),
                release_list.as_slice(),
                release_list.len(),
            ),
            (
                format!("/{DOWNLOAD_PATH}/v{version}/{checksum_name}"),
                checksum.as_bytes(),
                checksum.len(),
            ),
            (
                format!("/{DOWNLOAD_PATH}/v{version}/{name}"),
                bytes,
                content_length,
            ),
        ];
        for (path, body, size) in expected_responses {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = BufReader::new(&stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert_eq!(line.split_ascii_whitespace().nth(1).unwrap(), path);
            loop {
                line.clear();
                let read = request.read_line(&mut line).unwrap();
                if line == "\r\n" || read == 0 {
                    break;
                }
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            stream.write_all(body).unwrap();
        }
    });
    (source, thread)
}

#[test]
fn major_offer_is_separate_and_never_uses_a_lite_update() {
    let target = Target::WindowsNsis;
    let arch = "x86_64";
    let list = |version: &str, draft, pre, valid: bool| {
        let mut files = names(version, target, arch);
        if !valid {
            files.pop();
        }
        serde_json::from_value::<Release>(release(&format!("v{version}"), draft, pre, files))
            .unwrap()
    };
    let options = |current| {
        let mut offers = Candidates::default();
        offers.include(
            &[
                list("3.0.2", false, false, true),
                list("2.5.2", false, false, true),
                list("3.1.0", true, false, true),
                list("3.5.0", false, true, true),
            ],
            current,
            target,
            arch,
            &Source::GitHub,
        );
        offers.include(
            &[
                list("3.0.0", false, false, true),
                list("3.0.4", false, false, false),
                list("4.0.0", false, false, true),
            ],
            current,
            target,
            arch,
            &Source::GitHub,
        );
        offers.finish()
    };
    let bridge = options([2, 5, 1]);
    assert_eq!(bridge.regular.unwrap().version, "2.5.2");
    let major = bridge.upgrade.unwrap();
    assert_eq!(major.version, "3.0.2");
    assert!(!major.is_lightweight());
    assert!(options([2, 5, 0]).upgrade.is_none());
    let newer = options([3, 0, 0]);
    assert_eq!(newer.regular.unwrap().version, "3.0.2");
    assert!(newer.upgrade.is_none());
}

#[test]
fn opt_in_upgrade_uses_the_verified_package_path() {
    let (source, server) = serve_version(
        "3.0.0",
        "OpenPlayer_3.0.0_amd64.AppImage",
        INSTALLER,
        INSTALLER.len(),
    );
    let offers = offers_from([2, 5, 1], Target::LinuxAppImage, "x86_64", source).unwrap();
    assert!(offers.regular.is_none());
    let cache = tempfile::tempdir().unwrap();
    let downloaded = download(&offers.upgrade.unwrap(), cache.path()).unwrap();
    server.join().unwrap();
    downloaded.verify(downloaded.path()).unwrap();
    downloaded.remove().unwrap();
}

#[test]
fn stable_players_receive_verified_patch_updates() {
    for (version, target, arch, name) in [
        (
            "3.0.1",
            Target::LinuxAppImage,
            "x86_64",
            "OpenPlayer_3.0.1_amd64.AppImage",
        ),
        (
            "3.10.6",
            Target::MacDmg,
            "x86_64",
            "OpenPlayer_3.10.6_x64.dmg",
        ),
        (
            "4.0.1",
            Target::MacDmg,
            "aarch64",
            "OpenPlayer_4.0.1_arm64.dmg",
        ),
        (
            "4.0.1",
            Target::WindowsNsis,
            "x86_64",
            "OpenPlayer_4.0.1_x64-setup.exe",
        ),
        (
            "4.0.1",
            Target::LinuxDeb,
            "x86_64",
            "OpenPlayer_4.0.1_amd64.deb",
        ),
        (
            "4.0.1",
            Target::LinuxAppImage,
            "x86_64",
            "OpenPlayer_4.0.1_amd64.AppImage",
        ),
    ] {
        let (source, server) = serve_version(version, name, INSTALLER, INSTALLER.len());
        let mut current = stable_version(version).unwrap();
        current[2] -= 1;
        let offers = offers_from(current, target, arch, source).unwrap();
        assert!(offers.upgrade.is_none());
        let update = offers.regular.expect(name);
        assert_eq!(update.version, version);
        let cache = tempfile::tempdir().unwrap();
        let downloaded = download(&update, cache.path()).unwrap();
        server.join().unwrap();
        downloaded.verify(downloaded.path()).unwrap();
        downloaded.remove().unwrap();
    }
}
