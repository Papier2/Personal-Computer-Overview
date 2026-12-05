//! End-to-end MPRIS check against a real session bus. Skipped when no bus is
//! available (CI); run locally with `dbus-run-session cargo test -p vantage-desktop`.

use std::time::Duration;

use vantage_core::bus::{NowPlaying, PlaybackState, PlayerCommand};
use zbus::blocking::Connection;
use zbus::zvariant::OwnedValue;

#[test]
fn mpris_roundtrip() {
    let Ok(client) = Connection::session() else {
        eprintln!("no session bus; skipping");
        return;
    };
    let (cmd_tx, cmd_rx) = flume::unbounded();
    let np_tx = vantage_desktop::mpris::spawn(cmd_tx);
    np_tx
        .send(Some(NowPlaying {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            state: PlaybackState::Playing,
            duration: Some(Duration::from_secs(200)),
            volume: 0.7,
            ..Default::default()
        }))
        .unwrap();

    let dest = "org.mpris.MediaPlayer2.vantage";
    let path = "/org/mpris/MediaPlayer2";
    let player = "org.mpris.MediaPlayer2.Player";
    let get = |prop: &str| -> Option<OwnedValue> {
        client
            .call_method(Some(dest), path, Some("org.freedesktop.DBus.Properties"), "Get", &(player, prop))
            .ok()?
            .body()
            .deserialize()
            .ok()
    };
    // Wait for the name to be claimed.
    let mut status = None;
    for _ in 0..50 {
        status = get("PlaybackStatus");
        if status.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let status: String = status.expect("MPRIS name never appeared").try_into().unwrap();
    assert_eq!(status, "Playing");

    let meta: std::collections::HashMap<String, OwnedValue> = get("Metadata").unwrap().try_into().unwrap();
    let title: String = meta["xesam:title"].try_clone().unwrap().try_into().unwrap();
    assert_eq!(title, "Song");
    let len: i64 = meta["mpris:length"].try_clone().unwrap().try_into().unwrap();
    assert_eq!(len, 200_000_000);

    client.call_method(Some(dest), path, Some(player), "PlayPause", &()).unwrap();
    assert_eq!(cmd_rx.recv_timeout(Duration::from_secs(2)).unwrap(), PlayerCommand::PlayPause);

    client
        .call_method(
            Some(dest),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Set",
            &(player, "Volume", zbus::zvariant::Value::from(0.25f64)),
        )
        .unwrap();
    assert_eq!(cmd_rx.recv_timeout(Duration::from_secs(2)).unwrap(), PlayerCommand::SetVolume(0.25));

    // Relative seek from ~0 s by +30 s.
    client.call_method(Some(dest), path, Some(player), "Seek", &(30_000_000i64,)).unwrap();
    match cmd_rx.recv_timeout(Duration::from_secs(2)).unwrap() {
        PlayerCommand::Seek(d) => assert!((30.0..31.0).contains(&d.as_secs_f32()), "{d:?}"),
        other => panic!("unexpected {other:?}"),
    }
}
