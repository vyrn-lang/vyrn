//! `std/sound/speakers` over an SDL of our own, `tests/sound/fake_sdl.c`, whose speakers write what
//! they play to a file. The mixer's own tests are in `std/sound.vyrn`.

use crate::common;
use common::*;
use std::path::Path;

/// What `tests/sound/steps.vyrn` prints with the variables `set`, and the left samples it played.
fn heard(tag: &str, set: &[(&str, &str)]) -> Option<(String, Vec<f32>)> {
    let (prints, frames) = played(tag, "steps.vyrn", set)?;
    Some((prints, frames.iter().map(|frame| frame[0]).collect()))
}

/// What the program `name` of tests/sound prints, and the frames it played.
fn played(tag: &str, name: &str, set: &[(&str, &str)]) -> Option<(String, Vec<[f32; 2]>)> {
    let clang = vyrn_codegen::toolchain::find_clang();
    let clang = require_tools("clang", "CLANG", clang)?;
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sound");
    let dir = scratch(tag);
    let built = std::process::Command::new(clang)
        .args(["-shared", "-fPIC", "-pthread", "-o"])
        .args([dir.join("libSDL3.so.0"), from.join("fake_sdl.c")])
        .output()
        .expect("run clang");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let file = dir.join("heard");
    let out = (vyrn().arg("run").arg(from.join(name)))
        .env("LD_LIBRARY_PATH", &*dir)
        .env("HEARD", &file)
        .envs(set.iter().copied())
        .output()
        .expect("run vyrn");
    let bytes = std::fs::read(&file).unwrap_or_default();
    let sample = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let frames = (bytes.as_chunks::<8>().0.iter())
        .map(|b| [sample(&b[..4]), sample(&b[4..])])
        .collect();
    Some((norm(&out.stdout), frames))
}

/// The thread that mixes gets the recordings of ears, and tells ahead from behind by them.
#[test]
#[cfg(target_os = "linux")]
fn a_sound_at_a_place_is_heard_from_there() {
    let Some((prints, frames)) = played("sound-places", "places.vyrn", &[]) else {
        return;
    };
    assert_eq!(prints, "");
    // The strength of each side in each sound. Between two sounds are some 2,400 silent frames.
    let mut sounds: Vec<[f32; 2]> = Vec::new();
    let mut silent = usize::MAX;
    for frame in frames {
        if frame == [0.0, 0.0] {
            silent = silent.saturating_add(1);
            continue;
        }
        if silent > 1000 {
            sounds.push([0.0, 0.0]);
        }
        silent = 0;
        let last = sounds.last_mut().expect("a sound");
        last[0] += frame[0] * frame[0];
        last[1] += frame[1] * frame[1];
    }
    let [left, ahead, behind] = sounds[..] else {
        panic!("{sounds:?}");
    };
    assert!(left[0] > left[1] * 8.0, "{left:?}");
    assert!((ahead[0] / ahead[1] - 1.0).abs() < 0.01, "{ahead:?}");
    assert!(ahead[0] > behind[0] * 1.2, "{ahead:?} {behind:?}");
}

/// The mixing thread asks a thread of its own how a sound arrives, and the room's echo is heard.
#[test]
#[cfg(target_os = "linux")]
fn a_closed_room_echoes_and_the_open_air_does_not() {
    let Some((prints, frames)) = played("sound-rooms", "rooms.vyrn", &[]) else {
        return;
    };
    assert_eq!(prints, "");
    // How long each noise is louder than a hundredth.
    let loud: Vec<usize> = (frames.iter().enumerate())
        .filter(|(_, frame)| frame[0].abs() > 0.01)
        .map(|(at, _)| at)
        .collect();
    let parts: Vec<usize> = (loud.chunk_by(|a, b| b - a < 4800))
        .map(|part| part[part.len() - 1] - part[0])
        .collect();
    let [open, closed] = parts[..] else {
        panic!("{parts:?}");
    };
    assert!(open <= 9600, "{open}");
    assert!(closed > 14400, "{closed}");
}

/// The level and length of each part of `samples` that is not silent.
fn parts(samples: &[f32]) -> Vec<(f32, usize)> {
    (samples.chunk_by(|a, b| a == b))
        .filter(|part| part[0] != 0.0)
        .map(|part| (part[0], part.len()))
        .collect()
}

/// The sound goes on while the program does something else, and each sample is heard once.
#[test]
#[cfg(target_os = "linux")]
fn a_busy_program_does_not_stop_the_sound() {
    let Some((prints, samples)) = heard("sound", &[]) else {
        return;
    };
    assert_eq!(prints, "1\n0\nthe program has the speakers open already\n");
    assert_eq!(parts(&samples), [(0.25, 9600), (0.5, 2400)]);
}

#[test]
#[cfg(target_os = "linux")]
fn the_reason_a_system_gives_no_speakers_is_told() {
    let Some((prints, _)) = heard("sound-refused", &[("REFUSE", "1")]) else {
        return;
    };
    assert_eq!(prints, "the system gave no speakers: the fake refuses\n");
}

/// What belongs to another mixer is refused at the call, not later on the thread that mixes, also
/// if that mixer has something of the same number.
#[test]
fn what_is_of_another_mixer_is_refused_at_the_call() {
    for (call, what) in [
        ("let _ = other.play(clip)", "clip"),
        ("other.remove(clip)", "clip"),
        ("other.stop(playing)", "sound"),
        ("other.pause(group)", "group"),
    ] {
        let dir = scratch("sound-other");
        let program = format!(
            "import {{ print }} from \"std/io\"\n\
             import {{ Mixer, Sound }} from \"std/sound\"\n\
             fn main() -> Int64 {{\n\
             \x20   let mut one = Mixer.of()\n\
             \x20   let mut other = Mixer.of()\n\
             \x20   let clip = one.add(Sound.mono(48000, [0.5]))\n\
             \x20   let playing = one.play(clip)\n\
             \x20   let group = one.group()\n\
             \x20   let _ = other.play(other.add(Sound.mono(48000, [0.5])), group: other.group())\n\
             \x20   {call}\n\
             \x20   print(\"went on\")\n\
             \x20   return 0\n\
             }}\n"
        );
        let file = dir.join("other.vyrn");
        std::fs::write(&file, program).expect("write the program");
        let out = vyrn().arg("run").arg(&file).output().expect("run vyrn");
        assert_eq!(norm(&out.stdout), "");
        let said = norm(&out.stderr);
        assert!(
            said.contains(&format!("the {what} is of another mixer")),
            "{call}: {said}"
        );
    }
}

/// What the program `name` of tests/sound prints.
fn printed(name: &str) -> String {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sound");
    let out = (vyrn().arg("run").arg(name).current_dir(from))
        .output()
        .expect("run vyrn");
    format!("{}{}", norm(&out.stdout), norm(&out.stderr))
}

/// An Ogg Vorbis file is read as it was encoded, starts again if asked, and no damage traps.
#[test]
fn an_ogg_vorbis_file_is_read() {
    assert_eq!(
        printed("vorbis.vyrn"),
        "16000 4800 4800\ntrue\ntrue\n1 true\ntrue\n3200 true\n\
         the file has 1 frames a second, and 1,000 to 768,000 are read\n\
         the file is no Ogg Vorbis file, or a damaged one\n"
    );
}

/// An MP3 file is read without the silence its encoder added, also if it goes from one channel to
/// two, and no damage traps.
#[test]
fn an_mp3_file_is_read() {
    assert_eq!(
        printed("mp3.vyrn"),
        "16000 4800 4800\ntrue\ntrue\n1 true\ntrue\n1600 0 true\ntrue\n4655\n576\n\
         the file is no MP3 file, or a damaged one\n"
    );
}

/// A FLAC file is read exactly, a damaged block is silent and moves nothing after it, and no damage
/// traps or takes long.
#[test]
fn a_flac_file_is_read() {
    assert_eq!(
        printed("flac.vyrn"),
        "16000 4800 4800\ntrue\ntrue\n1 true\ntrue\n4800 true\n\
         400 6400 true\n400 6400 true\n400 6384 true\ntrue\n\
         the file is no FLAC file, or a damaged one\n"
    );
}

/// One call reads each format, told by the first bytes, and one plays it as music.
#[test]
fn a_sound_file_of_any_format_is_read() {
    assert_eq!(
        printed("files.vyrn"),
        "the sound takes more memory than allowed\ntone.ogg 4800 true 16000 4800\n\
         the sound takes more memory than allowed\ntone.mp3 4800 true 16000 4800\n\
         the sound takes more memory than allowed\ntone.flac 4800 true 16000 4800\n\
         the sound takes more memory than allowed\n8000 4 4\n\
         the file is no WAV, Ogg Vorbis, MP3 or FLAC file\n"
    );
}

/// Of 600,000 samples that waited, the last ten seconds are kept: 480,000, from sample 120,000 on.
#[test]
#[cfg(target_os = "linux")]
fn a_microphone_gives_what_it_heard_last() {
    let Some((prints, _)) = played("sound-record", "record.vyrn", &[]) else {
        return;
    };
    let first = (120_000 % 1024) as f32 / 1024.0;
    let used = "the program has the microphone open already";
    assert_eq!(prints, format!("{used}\ntrue\n480000 {first}\n"));
}

#[test]
#[cfg(target_os = "linux")]
fn a_refused_microphone_says_why() {
    let Some((prints, _)) = played("sound-deaf", "record.vyrn", &[("REFUSE", "1")]) else {
        return;
    };
    assert_eq!(prints, "there is no microphone: the fake refuses\n");
}
