//! FC-VIEW-01: one picture out of a video through `ffmpeg`, bounded, only where programs may run.

use std::os::unix::fs::PermissionsExt;
use std::time::Instant;

use filecraft_engine::{Context, Engine};
use filecraft_model::Location;
use filecraft_testkit::TempDir;

fn tool(t: &TempDir, script: &str) -> std::path::PathBuf {
    let p = t.file("bin/ffmpeg", format!("#!/bin/sh\n{script}\n").as_bytes());
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn video(t: &TempDir) -> Location {
    Location::Local(filecraft_platform::path_to_raw(&t.file("-i evil; name.mp4", b"not a video")))
}

fn engine(tool: std::path::PathBuf) -> Engine {
    Engine::new(Context::desktop().with_launch(vec!["true".into()]).with_video_tool(tool))
}

#[test]
fn the_program_gets_exact_arguments_and_its_output_is_the_picture() {
    let t = TempDir::new("video");
    let log = t.path().join("args");
    // Nothing at 3 s (a short video), a picture at 0 s.
    let tool = tool(&t, &format!("printf '%s\\n' \"$@\" >> '{}'\ncase \"$*\" in *'-ss 0'*) printf PNGDATA;; esac", log.display()));
    let loc = video(&t);
    let bytes = engine(tool).video_frame_task(&loc, 64).unwrap()().unwrap();
    assert_eq!(bytes, b"PNGDATA");
    let args = std::fs::read_to_string(log).unwrap();
    assert!(args.lines().any(|l| l == format!("file:{}/-i evil; name.mp4", t.path().display())), "{args}");
    assert!(args.contains("-protocol_whitelist\nfile,pipe\n") && args.contains("scale=w=64:h=64:"));
}

#[test]
fn a_program_that_hangs_or_floods_is_stopped() {
    let t = TempDir::new("video-bad");
    let loc = video(&t);
    let start = Instant::now();
    let e = engine(tool(&t, "exec sleep 60")).video_frame_task(&loc, 64).unwrap()().unwrap_err();
    assert!(start.elapsed().as_secs() < 20 && e.message.contains("too long"), "{}", e.message);
    let e = engine(tool(&t, "exec cat /dev/zero")).video_frame_task(&loc, 64).unwrap()().unwrap_err();
    assert!(e.message.contains("too much"));
    assert!(engine(tool(&t, "exit 1")).video_frame_task(&loc, 64).unwrap()().is_err());
}

#[test]
fn without_the_right_to_start_programs_there_is_none() {
    let t = TempDir::new("video-deny");
    let tool = tool(&t, "printf PNG");
    assert!(Engine::new(Context::desktop().with_video_tool(tool.clone())).video_frame_task(&video(&t), 64).is_none());
    assert!(Engine::new(Context::headless_cli().with_video_tool(tool)).video_tool().is_none());
}

/// With the real `ffmpeg`, when this machine has it.
#[test]
fn the_real_ffmpeg_makes_a_png() {
    let Some(ffmpeg) = filecraft_platform::find_program("ffmpeg") else { return };
    let t = TempDir::new("video-real");
    let f = t.path().join("v.mkv");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:s=320x200:d=1:r=5", "-c:v", "mpeg4"])
        .arg(&f)
        .status()
        .unwrap();
    assert!(made.success());
    let png = engine(ffmpeg).video_frame_task(&Location::Local(filecraft_platform::path_to_raw(&f)), 64).unwrap()().unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 64, "fitted to 64 pixels");
}
