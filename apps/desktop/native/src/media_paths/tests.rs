use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use super::{
    collect_media_files_cancellable, collect_media_files_from_paths,
    extensions::{SUPPORTED_MEDIA_EXTENSIONS, is_supported_media_path},
    natural_name_key,
    sort::sort_media_paths,
    startup::StartupMediaState,
};

fn create_temp_directory(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "openplayer-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after unix epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&directory).expect("temp directory should be created");
    directory
}

#[test]
fn collects_supported_media_files_sorted_by_natural_filename() {
    let directory = create_temp_directory("media-sort");
    for name in [
        "episode 10.mkv",
        "episode 2.mp4",
        "episode 01.avi",
        "episode 03.mxf",
        "episode 04.wv",
        "poster.jpg",
        "episode 3.txt",
    ] {
        std::fs::write(directory.join(name), b"fixture").expect("fixture should be written");
    }
    std::fs::create_dir(directory.join("nested.mp4")).expect("directory fixture should be created");

    let files = collect_media_files_from_paths(&[directory.to_string_lossy().into_owned()])
        .expect("media files should be read");
    let names: Vec<String> = files.iter().map(|path| media_file_name(path)).collect();

    let _ = std::fs::remove_dir_all(&directory);
    assert_eq!(
        names,
        vec![
            "episode 01.avi",
            "episode 2.mp4",
            "episode 03.mxf",
            "episode 04.wv",
            "episode 10.mkv"
        ]
    );
}

#[test]
fn startup_media_paths_filter_flags_and_unsupported_extensions() {
    let directory = create_temp_directory("startup-paths");
    let media = directory.join("clip 2.mp4");
    let media_late = directory.join("clip 10.mkv");
    let note = directory.join("notes.txt");
    std::fs::write(&media_late, b"media").expect("media fixture should be written");
    std::fs::write(&note, b"note").expect("note fixture should be written");
    std::fs::write(&media, b"media").expect("media fixture should be written");

    let state = StartupMediaState::from_args([
        OsString::from("openplayer.exe"),
        OsString::from("--flag"),
        note.clone().into_os_string(),
        media_late.clone().into_os_string(),
        media.clone().into_os_string(),
    ]);

    let names: Vec<String> = state
        .paths()
        .iter()
        .map(|path| media_file_name(path))
        .collect();
    let _ = std::fs::remove_dir_all(&directory);
    assert_eq!(names, vec!["clip 2.mp4", "clip 10.mkv"]);
}

#[test]
fn collects_media_files_from_mixed_files_and_directories() {
    let directory = create_temp_directory("mixed-paths");
    let clip_10 = directory.join("clip 10.mkv");
    let clip_2 = directory.join("clip 2.mp4");
    let note = directory.join("notes.txt");
    std::fs::write(&clip_10, b"media").expect("media fixture should be written");
    std::fs::write(&clip_2, b"media").expect("media fixture should be written");
    std::fs::write(&note, b"note").expect("note fixture should be written");

    let files = collect_media_files_from_paths(&[
        directory.to_string_lossy().to_string(),
        clip_10.to_string_lossy().to_string(),
        note.to_string_lossy().to_string(),
    ])
    .expect("mixed paths should be collected");
    let names: Vec<String> = files.iter().map(|path| media_file_name(path)).collect();
    let _ = std::fs::remove_dir_all(&directory);

    assert_eq!(names, vec!["clip 2.mp4", "clip 10.mkv"]);
}

fn media_file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .expect("path should have a UTF-8 file name")
        .to_string()
}

#[test]
fn extension_table_is_sorted_and_matches_mixed_case() {
    assert!(SUPPORTED_MEDIA_EXTENSIONS.windows(2).all(|e| e[0] < e[1]));
    for suffix in SUPPORTED_MEDIA_EXTENSIONS {
        assert!(is_supported_media_path(Path::new(&format!(
            "file.{}",
            suffix.to_uppercase()
        ))));
    }
    for name in [
        "file",
        "file.",
        "file.★",
        "file.jpg",
        "file.avi.exe",
        ".mkv",
    ] {
        assert!(!is_supported_media_path(Path::new(name)));
    }
}

#[test]
fn playlist_order_handles_numeric_runs_and_stable_folded_path_ties() {
    let mut paths = [
        "c/2.mp4",
        "c/02.mp4",
        "a/clip20.mkv",
        "b/CLIP2.mkv",
        "a/clip002.mkv",
        "a/clip2.mkv",
        "A/CLIP2.MKV",
        "c/0000.mp4",
        "c/0.mp4",
        "c/00.mp4",
        "c/1000000000000000000000000000000.mp4",
        "c/999999999999999999999999999999.mp4",
    ]
    .map(str::to_owned);
    sort_media_paths(&mut paths);
    assert_eq!(
        paths,
        [
            "c/0.mp4",
            "c/00.mp4",
            "c/0000.mp4",
            "c/2.mp4",
            "c/02.mp4",
            "c/999999999999999999999999999999.mp4",
            "c/1000000000000000000000000000000.mp4",
            "a/clip2.mkv",
            "A/CLIP2.MKV",
            "b/CLIP2.mkv",
            "a/clip002.mkv",
            "a/clip20.mkv",
        ]
    );
    assert!(natural_name_key("Épisode 2") == natural_name_key("épisode 2"));
    assert!(natural_name_key("第2集") < natural_name_key("第10集"));
}

#[test]
fn cancelled_directory_scan_does_not_open_a_partial_playlist() {
    use std::cell::Cell;

    let directory = create_temp_directory("cancel-paths");
    for i in 0..4 {
        std::fs::write(directory.join(format!("{i}.mp4")), []).unwrap();
    }
    let checks = Cell::new(0);
    let paths =
        collect_media_files_cancellable(&[directory.to_string_lossy().into_owned()], || {
            checks.set(checks.get() + 1);
            checks.get() >= 4
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&directory);
    assert_eq!(checks.get(), 4);
    assert!(paths.is_empty());
}

#[cfg(unix)]
#[test]
fn follows_file_links_but_skips_dangling_and_directory_links() {
    use std::os::unix::fs::symlink;

    let directory = create_temp_directory("media-links");
    std::fs::write(directory.join("real.mp4"), []).unwrap();
    symlink("real.mp4", directory.join("alias.mkv")).unwrap();
    symlink("missing", directory.join("dangling.mkv")).unwrap();
    symlink(".", directory.join("dir.avi")).unwrap();
    let paths =
        collect_media_files_from_paths(&[directory.to_string_lossy().into_owned()]).unwrap();
    let _ = std::fs::remove_dir_all(&directory);
    assert_eq!(
        paths.iter().map(|s| media_file_name(s)).collect::<Vec<_>>(),
        ["alias.mkv", "real.mp4"]
    );
}

#[test]
#[ignore = "measure 10,000 synthetic directory entries and one explicit duplicate"]
fn measure_playlist_collection() {
    use std::time::Instant;

    let directory = create_temp_directory("playlist-timing");
    for n in 0..10_000 {
        let suffix = if n % 2 == 0 { "mkv" } else { "jpeg" };
        let name = format!("Episode-{}-{}-媒体.{suffix}", (n * 631) % 10_000, n % 19);
        std::fs::File::create(directory.join(name)).unwrap();
    }
    let input = [
        directory.to_string_lossy().into_owned(),
        directory
            .join("Episode-1262-2-媒体.mkv")
            .to_string_lossy()
            .into_owned(),
    ];
    for run in 0..8 {
        let start = Instant::now();
        let playlist = collect_media_files_from_paths(&input).unwrap();
        let scan = start.elapsed();
        assert_eq!(playlist.len(), 5_000);
        let start = Instant::now();
        for _ in 0..500 {
            assert_eq!(
                collect_media_files_from_paths(&input[1..]).unwrap().len(),
                1
            );
        }
        eprintln!(
            "playlist run={run} collect={scan:?} file={:?}",
            start.elapsed() / 500
        );
    }
    let _ = std::fs::remove_dir_all(&directory);
}
