//! Measures once and prints Lab and the spectrum.

fn main() -> linshang_ls372::Result<()> {
    let mut meter = linshang_ls372::Meter::open()?;
    let lab = meter.measure()?.lab;
    println!("L {:.2}  a {:.2}  b {:.2}", lab.l, lab.a, lab.b);
    for (i, percent) in meter.spectrum()?.iter().enumerate() {
        println!("{} nm  {percent:.2} %", linshang_ls372::wavelength(i));
    }
    Ok(())
}
