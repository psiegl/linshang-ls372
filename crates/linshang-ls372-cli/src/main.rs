//! Command line for the Linshang LS372 colorimeter.

use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand, ValueEnum};
use linshang_ls372::{Error, HistoryEntry, Language, Meter, Reading, Settings, Spectrum, wavelength};
use serde_json::{Map, Value, json};

const UDEV_RULE: &str = include_str!("../70-ls372.rules");

/// Read the Linshang LS372 colorimeter over USB or Bluetooth.
#[derive(Parser)]
#[command(name = "ls372", version)]
struct Cli {
    /// Path from `ls372 list`, or for Bluetooth `ble` or `ble:NAME` [default: the first meter on USB]
    #[arg(short, long, global = true, value_name = "PATH")]
    device: Option<String>,
    /// Output format; json prints one object per line
    #[arg(short, long, global = true, value_enum, default_value_t = Format::Text)]
    format: Format,
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Format {
    Text,
    Json,
    Csv,
}

#[derive(Subcommand)]
enum Command {
    /// List the meters connected over USB
    List,
    /// Show serial number, firmware version, battery and status
    Info,
    /// Take measurements
    Measure {
        #[command(flatten)]
        readings: Readings,
        /// Seconds between two measurements
        #[arg(short, long, default_value = "0", value_parser = seconds)]
        interval: Duration,
    },
    /// Wait for measurements taken with the meter's own button
    Wait {
        #[command(flatten)]
        readings: Readings,
        /// Give up after this many seconds without a press [default: never]
        #[arg(short, long, value_parser = seconds)]
        timeout: Option<Duration>,
    },
    /// Show the spectrum of the last measurement, without a new one
    Spectrum,
    /// Show the readings saved on the meter itself
    History,
    /// Show the meter's language and Auto Off, or change them
    Settings {
        /// Set the language of the meter's menu
        #[arg(long, value_parser = ["chinese", "english", "turkish"])]
        language: Option<String>,
        /// Switch the meter off after 1 to 30 minutes without use, or never with `off`
        #[arg(long, value_name = "MINUTES|off", value_parser = auto_off)]
        auto_off: Option<AutoOff>,
    },
    /// Calibrate the meter to white; it must stand on its closed white cap
    Calibrate {
        /// Don't ask whether the meter is on its white cap
        #[arg(short, long)]
        yes: bool,
    },
    /// Print the udev rule that gives Linux users access to the meter
    UdevRule,
}

#[derive(Args)]
struct Readings {
    /// Number of measurements
    #[arg(short = 'n', long, default_value_t = 1, value_name = "N")]
    count: u32,
    /// Values to print, in this order [default: all but the spectrum; text also leaves out luv and xyz]
    #[arg(long, value_enum, value_delimiter = ',', value_name = "VALUES")]
    show: Vec<Show>,
    /// Include the spectrum, in addition to the other values
    #[arg(short, long)]
    spectrum: bool,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Show {
    /// CIE L*a*b*
    Lab,
    /// CIE L*u*v*
    Luv,
    /// CIE L*C*h
    Lch,
    /// CIE XYZ, calculated from Y, x, y
    Xyz,
    /// CIE Y, x, y
    Yxy,
    /// sRGB
    Rgb,
    /// Reflectance from 400 to 700 nm
    Spectrum,
}

impl Readings {
    /// The values to print, each once.
    fn shown(&self, format: Format) -> Vec<Show> {
        let mut wanted = self.show.clone();
        if wanted.is_empty() {
            wanted = vec![Show::Lab, Show::Luv, Show::Lch, Show::Xyz, Show::Yxy, Show::Rgb];
            wanted.retain(|&v| format != Format::Text || !matches!(v, Show::Luv | Show::Xyz));
        }
        if self.spectrum {
            wanted.push(Show::Spectrum);
        }
        let mut shown = Vec::new();
        for v in wanted {
            if !shown.contains(&v) {
                shown.push(v);
            }
        }
        shown
    }
}

/// Minutes, or `None` for never.
#[derive(Clone, Copy)]
struct AutoOff(Option<u8>);

fn auto_off(s: &str) -> Result<AutoOff, String> {
    match s.parse() {
        _ if s == "off" => Ok(AutoOff(None)),
        Ok(minutes @ 1..=30) => Ok(AutoOff(Some(minutes))),
        _ => Err("must be 1 to 30 minutes, or off".into()),
    }
}

fn seconds(s: &str) -> Result<Duration, String> {
    let s: f64 = s.parse().map_err(|_| "not a number".to_owned())?;
    Duration::try_from_secs_f64(s).map_err(|e| e.to_string())
}

/// One output record: names and values, in order.
fn record(r: &Reading, spectrum: Option<&Spectrum>, shown: &[Show]) -> Map<String, Value> {
    let mut m = Map::new();
    for v in shown {
        let numbers = match v {
            Show::Lab => [("L", r.lab.l), ("a", r.lab.a), ("b", r.lab.b)],
            Show::Luv => [("luv_L", r.luv.l), ("u", r.luv.u), ("v", r.luv.v)],
            Show::Lch => [("lch_L", r.lch.l), ("C", r.lch.c), ("h", r.lch.h)],
            Show::Xyz => {
                let xyz = r.xyz();
                [("X", xyz.x), ("Y", xyz.y), ("Z", xyz.z)]
            }
            Show::Yxy => [("Y", r.yxy.luminance), ("x", r.yxy.x), ("y", r.yxy.y)],
            Show::Rgb => {
                m.insert("rgb".into(), json!(r.rgb));
                continue;
            }
            Show::Spectrum => {
                m.insert("spec".into(), json!(spectrum));
                continue;
            }
        };
        m.extend(numbers.map(|(k, v)| (k.to_owned(), json!(v))));
    }
    m
}

/// One line of text; L*, the same in Lab, Luv and LCh, appears only once.
fn text(r: &Reading, shown: &[Show]) -> String {
    let mut parts = Vec::new();
    let mut lightness = Some(format!("L* {:6.2}  ", r.lab.l));
    for v in shown {
        let mut l = || lightness.take().unwrap_or_default();
        parts.push(match v {
            Show::Lab => format!("{}a* {:6.2}  b* {:6.2}", l(), r.lab.a, r.lab.b),
            Show::Luv => format!("{}u* {:6.2}  v* {:6.2}", l(), r.luv.u, r.luv.v),
            Show::Lch => format!("{}C* {:6.2}  h {:5.1}°", l(), r.lch.c, r.lch.h),
            Show::Xyz => {
                let xyz = r.xyz();
                format!("X {:6.2}  Y {:6.2}  Z {:6.2}", xyz.x, xyz.y, xyz.z)
            }
            Show::Yxy => format!("Y {:6.2}  x {:.4}  y {:.4}", r.yxy.luminance, r.yxy.x, r.yxy.y),
            Show::Rgb => format!("#{:02X}{:02X}{:02X}", r.rgb[0], r.rgb[1], r.rgb[2]),
            Show::Spectrum => continue, // gets lines of its own
        });
    }
    parts.join("   ")
}

/// CSV columns of a record: the lists get a column per value.
fn csv(m: &Map<String, Value>) -> (Vec<String>, Vec<String>) {
    let mut columns = (Vec::new(), Vec::new());
    for (key, value) in m {
        let Value::Array(values) = value else {
            columns.0.push(key.clone());
            columns.1.push(value.to_string());
            continue;
        };
        for (i, v) in values.iter().enumerate() {
            columns.0.push(if key == "rgb" {
                ["R", "G", "B"][i].into()
            } else {
                format!("{}nm", wavelength(i))
            });
            columns.1.push(v.to_string());
        }
    }
    columns
}

/// Prints a reading, with the spectrum fetched from the meter if it is shown.
fn print_reading(
    out: &mut impl Write,
    format: Format,
    shown: &[Show],
    first: bool,
    r: &Reading,
    meter: &Meter,
) -> Result<(), Box<dyn std::error::Error>> {
    let spectrum = shown.contains(&Show::Spectrum).then(|| meter.spectrum()).transpose()?;
    match format {
        Format::Json => writeln!(out, "{}", Value::Object(record(r, spectrum.as_ref(), shown)))?,
        Format::Csv => {
            let (names, values) = csv(&record(r, spectrum.as_ref(), shown));
            if first {
                writeln!(out, "{}", names.join(","))?;
            }
            writeln!(out, "{}", values.join(","))?;
        }
        Format::Text => {
            let line = text(r, shown);
            if !line.is_empty() {
                writeln!(out, "{line}")?;
            }
            if let Some(s) = &spectrum {
                print_spectrum(out, format, s)?;
            }
        }
    }
    Ok(out.flush()?)
}

fn print_settings(out: &mut impl Write, format: Format, s: &Settings) -> io::Result<()> {
    let Settings { language, auto_off, auto_off_minutes: minutes } = s;
    match format {
        Format::Json => {
            let values = json!({
                "language": language.to_string(),
                "auto_off": auto_off,
                "auto_off_minutes": minutes,
            });
            writeln!(out, "{values}")
        }
        Format::Csv => writeln!(out, "language,auto_off,auto_off_minutes\n{language},{auto_off},{minutes}"),
        Format::Text => {
            let state = if *auto_off { "on" } else { "off" };
            writeln!(out, "Language  {language}\nAuto Off  {state}, {minutes} min")
        }
    }
}

fn print_history(out: &mut impl Write, format: Format, entries: &[HistoryEntry]) -> io::Result<()> {
    if format == Format::Csv {
        writeln!(out, "name,L,a,b")?;
    }
    for HistoryEntry { name, lab } in entries {
        let (l, a, b) = (lab.l, lab.a, lab.b);
        match format {
            Format::Json => writeln!(out, "{}", json!({ "name": name, "L": l, "a": a, "b": b }))?,
            Format::Csv => writeln!(out, "\"{}\",{l:?},{a:?},{b:?}", name.replace('"', "\"\""))?,
            Format::Text => writeln!(out, "{name:16}  L* {l:6.2}  a* {a:6.2}  b* {b:6.2}")?,
        }
    }
    Ok(())
}

fn print_spectrum(out: &mut impl Write, format: Format, s: &Spectrum) -> io::Result<()> {
    match format {
        Format::Json => writeln!(out, "{}", json!({ "spec": s })),
        Format::Csv => {
            writeln!(out, "nm,reflectance_percent")?;
            s.iter().enumerate().try_for_each(|(i, v)| writeln!(out, "{},{v:?}", wavelength(i)))
        }
        Format::Text => s.iter().enumerate().try_for_each(|(i, v)| {
            let bar = "█".repeat((v / 2.0).round() as usize);
            writeln!(out, "{} nm {v:6.2} % {bar}", wavelength(i))
        }),
    }
}

/// Set by Ctrl-C while connected over Bluetooth.
static STOP: AtomicBool = AtomicBool::new(false);
/// How often waits look at `STOP`.
const SLICE: Duration = Duration::from_millis(100);

/// The error with which `STOP` ends the program.
fn check_stop() -> io::Result<()> {
    if STOP.load(Ordering::Relaxed) { Err(io::ErrorKind::Interrupted.into()) } else { Ok(()) }
}

/// Over Bluetooth, Ctrl-C has to end the program in order: the system keeps
/// the connection of a killed program, and the meter would stay out of reach.
/// A second Ctrl-C kills it anyway.
#[cfg(unix)]
fn stop_in_order() -> Result<(), ctrlc::Error> {
    ctrlc::set_handler(|| {
        if STOP.swap(true, Ordering::Relaxed) {
            std::process::exit(130);
        }
    })
}

fn pause(time: Duration) -> io::Result<()> {
    let start = Instant::now();
    while start.elapsed() < time {
        check_stop()?;
        std::thread::sleep(time.saturating_sub(start.elapsed()).min(SLICE));
    }
    check_stop()
}

fn wait_button(meter: &Meter, timeout: Option<Duration>) -> Result<Reading, Box<dyn std::error::Error>> {
    let start = Instant::now();
    loop {
        // In slices; no part of a reading gets lost between them.
        let left = timeout.map_or(SLICE, |t| t.saturating_sub(start.elapsed()).min(SLICE));
        match meter.wait_button(Some(left)) {
            Err(Error::Timeout) if timeout.is_none_or(|t| start.elapsed() < t) => check_stop()?,
            result => return Ok(result?),
        }
    }
}

/// Asks before a calibration; anything but yes means no.
fn confirm_calibration() -> Result<(), Box<dyn std::error::Error>> {
    eprint!(
        "The meter must stand on its white cap, clean and closed. On anything else, all\n\
         later readings are wrong until the next proper calibration.\n\
         Is it on its white cap? [y/N] "
    );
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    match answer.trim().to_lowercase().as_str() {
        "y" | "yes" => Ok(()),
        _ => Err("not calibrated".into()),
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let out = &mut io::stdout().lock();
    let format = cli.format;
    match cli.command {
        Command::UdevRule => {
            write!(out, "{UDEV_RULE}")?;
            return Ok(());
        }
        Command::List => {
            let found = linshang_ls372::list()?;
            if found.is_empty() {
                return Err(Error::NotFound.into());
            }
            if format == Format::Csv {
                writeln!(out, "path,product")?;
            }
            for d in found {
                match format {
                    Format::Json => writeln!(out, "{}", json!({ "path": d.path, "product": d.product }))?,
                    Format::Csv => writeln!(out, "{},\"{}\"", d.path, d.product.replace('"', "\"\""))?,
                    Format::Text => writeln!(out, "{}  {}", d.path, d.product)?,
                }
            }
            return Ok(());
        }
        _ => {}
    }

    if let Command::Calibrate { yes: false } = cli.command {
        confirm_calibration()?;
    }

    #[cfg(unix)]
    if cli.device.as_ref().is_some_and(|d| d == "ble" || d.starts_with("ble:")) {
        stop_in_order()?;
    }
    let meter = match &cli.device {
        Some(path) => Meter::open_path(path)?,
        None => Meter::open()?,
    };
    match cli.command {
        Command::List | Command::UdevRule => unreachable!("handled above"),
        Command::Info => {
            let (serial, firmware) = (meter.serial()?, meter.firmware()?);
            let (battery, code) = (meter.battery()?, meter.error_code()?);
            match format {
                Format::Json => {
                    let values = json!({
                        "serial": serial,
                        "firmware": firmware,
                        "battery_volts": battery,
                        "error_code": code,
                    });
                    writeln!(out, "{values}")?;
                }
                Format::Csv => writeln!(
                    out,
                    "serial,firmware,battery_volts,error_code\n{serial},{firmware:.2},{battery:.1},{code}"
                )?,
                Format::Text => {
                    let status = if code == 0 { "ok".into() } else { format!("error {code}") };
                    writeln!(
                        out,
                        "serial    {serial}\nfirmware  {firmware:.2}\nbattery   {battery:.1} V\nstatus    {status}"
                    )?;
                }
            }
        }
        Command::Calibrate { .. } => {
            meter.calibrate()?;
            eprintln!("Calibrated.");
        }
        Command::Spectrum => print_spectrum(out, format, &meter.spectrum()?)?,
        Command::Settings { language, auto_off } => {
            if let Some(language) = language {
                meter.set_language(language.parse::<Language>()?)?;
            }
            if let Some(AutoOff(minutes)) = auto_off {
                meter.set_auto_off(minutes)?;
            }
            print_settings(out, format, &meter.settings()?)?;
        }
        Command::History => {
            let entries = meter.history()?;
            print_history(out, format, &entries)?;
            if entries.is_empty() {
                eprintln!("ls372: no readings are saved on the meter");
            }
        }
        Command::Measure { readings, interval } => {
            let shown = readings.shown(format);
            for i in 0..readings.count {
                check_stop()?;
                if i > 0 {
                    pause(interval)?;
                }
                let r = meter.measure()?;
                print_reading(out, format, &shown, i == 0, &r, &meter)?;
            }
        }
        Command::Wait { readings, timeout } => {
            let shown = readings.shown(format);
            for i in 0..readings.count {
                let r = wait_button(&meter, timeout)?;
                print_reading(out, format, &shown, i == 0, &r, &meter)?;
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let Err(e) = run(Cli::parse()) else { return ExitCode::SUCCESS };
    match e.downcast_ref::<io::Error>().map(io::Error::kind) {
        Some(io::ErrorKind::BrokenPipe) => return ExitCode::SUCCESS, // the reader, such as `head`, has seen enough
        Some(io::ErrorKind::Interrupted) => return ExitCode::from(130), // as a shell reports Ctrl-C
        _ => {}
    }
    eprintln!("ls372: {e}");
    if cfg!(target_os = "linux")
        && matches!(e.downcast_ref(), Some(Error::Open(e)) if !e.starts_with("Bluetooth"))
    {
        eprintln!("If access is denied, install the udev rule: ls372 udev-rule");
    }
    ExitCode::FAILURE
}
