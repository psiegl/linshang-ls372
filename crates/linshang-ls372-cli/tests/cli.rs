//! Runs the program against the simulated meter.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ls372")).args(["--device", "sim"]).args(args).output().unwrap()
}

fn stdout(args: &[&str]) -> String {
    let out = run(args);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn info() {
    let text = "serial    12345678\nfirmware  4.15\nbattery   4.1 V\nstatus    ok\n";
    assert_eq!(stdout(&["info"]), text);
    let json = "{\"serial\":12345678,\"firmware\":4.15,\"battery_volts\":4.1,\"error_code\":0}\n";
    assert_eq!(stdout(&["-f", "json", "info"]), json);
    let csv = "serial,firmware,battery_volts,error_code\n12345678,4.15,4.1,0\n";
    assert_eq!(stdout(&["-f", "csv", "info"]), csv);
}

#[test]
fn calibrate_only_after_a_yes() {
    let run = |device: &str, args: &[&str], answer: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ls372"))
            .args(["--device", device, "calibrate"])
            .args(args)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // With --yes, the program may end without reading.
        let _ = child.stdin.take().unwrap().write_all(answer.as_bytes());
        let out = child.wait_with_output().unwrap();
        (out.status.success(), String::from_utf8(out.stderr).unwrap())
    };
    for answer in ["", "\n", "n\n", "maybe\n"] {
        let (done, message) = run("sim", &[], answer);
        assert!(!done && message.contains("white cap") && message.ends_with("not calibrated\n"), "{message}");
    }
    let (done, message) = run("sim", &[], "y\n");
    assert!(done && message.ends_with("Calibrated.\n"), "{message}");
    assert_eq!(run("sim", &["--yes"], ""), (true, "Calibrated.\n".into()));
    let (done, message) = run("sim:lost", &["--yes"], "");
    assert!(!done && message.contains("calibration failed (code 1)"), "{message}");
}

#[test]
fn measure_text() {
    let out = stdout(&["measure", "-n", "2"]);
    assert_eq!(out.lines().count(), 2);
    assert!(out.starts_with("L*  62.19  a*  -3.62  b*  -2.57 "), "{out}");
    assert!(out.contains("#8E989B"), "{out}");
}

#[test]
fn measure_json() {
    let out = stdout(&["measure", "--show", "lab,luv,lch,yxy,rgb,spectrum", "-f", "json"]);
    assert!(
        out.starts_with(
            r#"{"L":62.19,"a":-3.62,"b":-2.57,"luv_L":62.19,"u":2.74,"v":12.56,"lch_L":62.19,"C":4.42,"h":215.3,"Y":30.62,"x":0.3325,"y":0.3562,"rgb":[142,152,155],"spec":[26.2,28.2,"#
        ),
        "{out}"
    );
}

#[test]
fn measure_csv() {
    let out = stdout(&["measure", "-s", "-n", "2", "-f", "csv"]);
    let rows: Vec<Vec<&str>> = out.lines().map(|l| l.split(',').collect()).collect();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.len() == 14 + 3 + 31));
    assert_eq!((rows[0][14], rows[0][17], rows[0][47]), ("R", "400nm", "700nm"));
    assert_eq!((rows[2][0], rows[2][47]), ("26.36", "12.79"));
}

#[test]
fn show_text() {
    assert_eq!(stdout(&["measure", "--show", "lab,rgb"]), "L*  62.19  a*  -3.62  b*  -2.57   #8E989B\n");
    assert_eq!(stdout(&["measure", "--show", "rgb,lch"]), "#8E989B   L*  62.19  C*   4.42  h 215.3°\n");
    assert_eq!(stdout(&["wait", "--show", "luv"]), "L*  62.19  u*   2.74  v*  12.56\n");
    assert_eq!(stdout(&["measure", "--show", "xyz"]), "X  28.58  Y  30.62  Z  26.76\n");
    let spectrum = stdout(&["measure", "--show", "spectrum"]);
    assert_eq!(spectrum.lines().count(), 31);
    assert!(spectrum.starts_with("400 nm  26.20 %"), "{spectrum}");
}

#[test]
fn show_json_and_csv() {
    let json = stdout(&["measure", "--show", "rgb,lab,rgb", "-f", "json"]);
    assert_eq!(json, "{\"rgb\":[142,152,155],\"L\":62.19,\"a\":-3.62,\"b\":-2.57}\n");
    assert_eq!(stdout(&["measure", "--show", "yxy", "-f", "csv"]), "Y,x,y\n30.62,0.3325,0.3562\n");
    let with_spectrum = stdout(&["measure", "--show", "lab,spectrum", "-s", "-f", "csv"]);
    assert_eq!(with_spectrum.lines().next().unwrap().split(',').count(), 3 + 31);
    assert_eq!(run(&["measure", "--show", "cmyk"]).status.code(), Some(2));
}

#[test]
fn settings() {
    assert_eq!(stdout(&["settings"]), "Language  English\nAuto Off  on, 15 min\n");
    let csv = "language,auto_off,auto_off_minutes\nEnglish,true,15\n";
    assert_eq!(stdout(&["settings", "-f", "csv"]), csv);
    let json = "{\"language\":\"English\",\"auto_off\":true,\"auto_off_minutes\":15}\n";
    assert_eq!(stdout(&["settings", "-f", "json"]), json);
    let changed = stdout(&["settings", "--language", "turkish", "--auto-off", "30"]);
    assert_eq!(changed, "Language  Turkish\nAuto Off  on, 30 min\n");
    assert_eq!(stdout(&["settings", "--auto-off", "off"]), "Language  English\nAuto Off  off, 15 min\n");
    for wrong in [["--auto-off", "0"], ["--auto-off", "31"], ["--auto-off", "on"], ["--language", "klingon"]]
    {
        assert_eq!(run(&[&["settings"], &wrong[..]].concat()).status.code(), Some(2), "{wrong:?}");
    }
}

#[test]
fn history() {
    let text = "lab1white         L*  62.19  a*  -3.62  b*  -2.57\n\
                lab1blue          L*  26.36  a*   0.19  b* -37.35\n";
    assert_eq!(stdout(&["history"]), text);
    let csv = "name,L,a,b\n\"lab1white\",62.19,-3.62,-2.57\n\"lab1blue\",26.36,0.19,-37.35\n";
    assert_eq!(stdout(&["history", "-f", "csv"]), csv);
    let json = stdout(&["history", "-f", "json"]);
    assert_eq!(json.lines().next(), Some(r#"{"name":"lab1white","L":62.19,"a":-3.62,"b":-2.57}"#));
}

#[test]
fn wait_for_the_button() {
    assert!(stdout(&["wait", "-n", "2"]).starts_with("L*  62.19"));
    let out = run(&["wait", "--timeout", "0.05"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("did not answer in time"));
}

#[test]
fn missing_device() {
    let out =
        Command::new(env!("CARGO_BIN_EXE_ls372")).args(["-d", "/nonexistent", "info"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot open the meter"));
}
