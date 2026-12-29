use crate::{Player, RATE, Recorder};
use std::path::{Path, PathBuf};

/// Beeps, each second at a pitch of its own: 300 Hz, 400 Hz and so on.
fn beeps(seconds: u32, rate: u32, loudness: f32) -> Vec<f32> {
    (0..seconds * rate)
        .map(|i| {
            let pitch = 300.0 + 100.0 * f64::from(i / rate);
            let t = f64::from(i) / f64::from(rate);
            (t * pitch * std::f64::consts::TAU).sin() as f32 * loudness
        })
        .collect()
}

fn record(dir: &Path, sound: &[f32], rate: u32) -> PathBuf {
    let path = dir.join("recording.ogg");
    let mut recorder = Recorder::create(&path, rate).unwrap();
    // As uneven as a microphone gives it.
    for chunk in sound.chunks(rate as usize / 97) {
        recorder.push(chunk).unwrap();
    }
    recorder.finish().unwrap();
    path
}

fn plain(path: &Path) -> Player {
    let mut player = Player::open(path, RATE).unwrap();
    player.set_improved(false).unwrap();
    player
}

fn read(player: &mut Player, millis: usize) -> Vec<f32> {
    let mut out = vec![0.0; millis * RATE as usize / 1000];
    let len = player.read(&mut out).unwrap();
    out.truncate(len);
    out
}

/// By how often the sound crosses zero.
fn pitch(sound: &[f32]) -> f64 {
    let crossings = sound
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    crossings as f64 * f64::from(RATE) / sound.len() as f64
}

fn loudness(sound: &[f32]) -> f32 {
    (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).sqrt()
}

#[test]
fn a_recording_plays_as_it_was_from_any_place() {
    let dir = tempfile::tempdir().unwrap();
    for rate in [16_000, 44_100, 48_000, 96_000] {
        let path = record(dir.path(), &beeps(5, rate, 0.4), rate);
        let mut player = plain(&path);
        assert!((player.length() as i64 - 5000).abs() <= 1, "{rate}");
        let all = read(&mut player, 6000);
        assert!(
            (all.len() as i64 - 5 * i64::from(RATE)).abs() < 50,
            "{rate}"
        );
        assert!((loudness(&all) - 0.4 / 2f32.sqrt()).abs() < 0.03, "{rate}");
        assert_eq!(read(&mut player, 100).len(), 0);
        for second in [3, 0, 4, 2] {
            player.seek(second * 1000 + 100).unwrap();
            assert_eq!(player.position(), second * 1000 + 100);
            let heard = pitch(&read(&mut player, 800));
            let wanted = 300.0 + 100.0 * second as f64;
            assert!(
                (heard - wanted).abs() < 8.0,
                "{rate}: {heard}, not {wanted}"
            );
            assert_eq!(player.position(), second * 1000 + 900);
        }
    }
}

#[test]
fn other_speeds_keep_the_pitch() {
    let dir = tempfile::tempdir().unwrap();
    let path = record(dir.path(), &beeps(6, RATE, 0.4), RATE);
    for speed in [0.75, 1.5, 2.0] {
        let mut player = plain(&path);
        player.set_speed(speed).unwrap();
        let all = read(&mut player, 10_000);
        let seconds = all.len() as f64 / f64::from(RATE);
        assert!((seconds - 6.0 / speed).abs() < 0.1, "{speed}: {seconds} s");
        player.seek(4100).unwrap();
        let heard = pitch(&read(&mut player, (800.0 / speed) as usize));
        assert!((heard - 700.0).abs() < 15.0, "{speed}: {heard}");
        let at = player.position() as i64;
        assert!((at - 4900).abs() < 60, "{speed}: {at}");
    }
}

#[test]
fn a_crash_loses_only_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.ogg");
    let mut recorder = Recorder::create(&path, RATE).unwrap();
    recorder.push(&beeps(5, RATE, 0.4)).unwrap();
    recorder.push(&beeps(1, RATE, 0.4)[..24_000]).unwrap();
    assert_eq!(recorder.millis(), 5500);
    // Nothing is finished or flushed.
    std::mem::forget(recorder);
    let mut player = plain(&path);
    assert!((4900..=5000).contains(&player.length()));
    player.seek(4100).unwrap();
    assert!((pitch(&read(&mut player, 500)) - 700.0).abs() < 8.0);

    // Cut anywhere it still opens or says why not.
    let whole = std::fs::read(&path).unwrap();
    for len in (0..whole.len()).step_by(997) {
        std::fs::write(&path, &whole[..len]).unwrap();
        if let Ok(mut player) = Player::open(&path, RATE) {
            read(&mut player, 6000);
        }
    }
}

#[test]
fn damage_is_played_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = record(dir.path(), &beeps(3, RATE, 0.4), RATE);
    let whole = std::fs::read(&path).unwrap();
    for seed in 0..40usize {
        let mut bytes = whole.clone();
        for k in 0..20 {
            let at = (seed * 7919 + k * 104_729) % bytes.len();
            bytes[at] = bytes[at].wrapping_mul(31).wrapping_add(seed as u8);
        }
        std::fs::write(&path, &bytes).unwrap();
        if let Ok(mut player) = Player::open(&path, RATE) {
            read(&mut player, 4000);
            let _ = player.seek(1500);
            read(&mut player, 500);
        }
    }
    std::fs::write(&path, b"not a recording").unwrap();
    assert!(Player::open(&path, RATE).is_err());
}

/// A buzz through moving formants, in syllables: enough of a voice for the denoiser.
fn voice(seconds: u32, loudness: f32) -> Vec<f32> {
    let rate = RATE as f32;
    let mut phase = 0.0f32;
    let mut formants = [[0.0f32; 2]; 3];
    let raw: Vec<f32> = (0..seconds * RATE)
        .map(|i| {
            let t = i as f32 / rate;
            phase = (phase + (120.0 + 20.0 * (t * 2.0).sin()) / rate).fract();
            let buzz = if phase < 0.1 { 1.0 } else { -0.1 };
            let open = (t * 4.0 * std::f32::consts::PI).sin().max(0.0);
            let wobble = (t * 5.0).sin();
            let at = [600.0 + 150.0 * wobble, 1300.0 - 300.0 * wobble, 2500.0];
            let mut out = 0.0;
            for (state, frequency) in formants.iter_mut().zip(at) {
                let turn = std::f32::consts::TAU * frequency / rate;
                let y = buzz + 1.98 * turn.cos() * state[0] - 0.9801 * state[1];
                *state = [y, state[0]];
                out += y;
            }
            out * open
        })
        .collect();
    let peak = raw.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    raw.iter().map(|s| s / peak * loudness).collect()
}

fn noise(samples: usize, loudness: f32) -> Vec<f32> {
    let mut seed = 1u32;
    let next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 8_388_608.0 - 1.0
    };
    std::iter::repeat_with(next)
        .take(samples)
        .map(|s| s * loudness)
        .collect()
}

#[test]
fn a_quiet_voice_in_noise_becomes_clear() {
    let dir = tempfile::tempdir().unwrap();
    // Four seconds of someone far away, then only the room.
    let mut sound = voice(6, 0.05);
    sound.extend(vec![0.0; 3 * RATE as usize]);
    for (s, n) in sound.iter_mut().zip(noise(9 * RATE as usize, 0.004)) {
        *s += n;
    }
    let path = record(dir.path(), &sound, RATE);
    let parts = |improved: bool| {
        let mut player = Player::open(&path, RATE).unwrap();
        player.set_improved(improved).unwrap();
        player.seek(3000).unwrap();
        let voice = loudness(&read(&mut player, 2500));
        player.seek(7500).unwrap();
        (voice, loudness(&read(&mut player, 1000)))
    };
    let (voice_before, room_before) = parts(false);
    let (voice_after, room_after) = parts(true);
    assert!(
        voice_after > 3.0 * voice_before,
        "{voice_before} to {voice_after}"
    );
    let (before, after) = (voice_before / room_before, voice_after / room_after);
    assert!(after > 2.0 * before, "over the room: {before} to {after}");
}

#[test]
fn loud_sound_never_clips() {
    let dir = tempfile::tempdir().unwrap();
    let mut sound = voice(3, 0.05);
    sound.extend(voice(2, 1.0));
    let path = record(dir.path(), &sound, RATE);
    let mut player = Player::open(&path, RATE).unwrap();
    let all = read(&mut player, 6000);
    assert!(all.iter().all(|s| s.abs() <= 0.901));
    // The place is where it was asked for, improved or not.
    player.seek(2500).unwrap();
    assert!((player.position() as i64 - 2500).abs() <= 10);
}
