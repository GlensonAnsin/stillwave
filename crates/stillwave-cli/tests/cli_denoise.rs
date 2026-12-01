use assert_cmd::Command;
use stillwave_core::wav::{read_mono_48k, write_mono_48k};

#[test]
fn passthrough_model_preserves_audio_and_length() {
    let dir = std::env::temp_dir();
    let (i, o) = (dir.join("sw_cli_in.wav"), dir.join("sw_cli_out.wav"));
    let x: Vec<f32> = (0..24_000).map(|n| (n as f32 * 0.05).sin() * 0.4).collect();
    write_mono_48k(&i, &x).unwrap();
    Command::cargo_bin("stillwave").unwrap()
        .args(["denoise", i.to_str().unwrap(), o.to_str().unwrap(), "--model", "passthrough"])
        .assert().success();
    let y = read_mono_48k(&o).unwrap();
    assert_eq!(x, y);
}

#[test]
fn deepfilter_model_keeps_length() {
    let dir = std::env::temp_dir();
    let (i, o) = (dir.join("sw_cli_in2.wav"), dir.join("sw_cli_out2.wav"));
    let x: Vec<f32> = (0..30_000).map(|n| (n as f32 * 0.02).sin() * 0.3).collect();
    write_mono_48k(&i, &x).unwrap();
    Command::cargo_bin("stillwave").unwrap()
        .args(["denoise", i.to_str().unwrap(), o.to_str().unwrap()])
        .assert().success();
    assert_eq!(read_mono_48k(&o).unwrap().len(), x.len());
}
