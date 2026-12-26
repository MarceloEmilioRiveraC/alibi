//! Films a page by itself, to try steps by hand or to make the recording of the demo:
//! `cargo run --example film -- out.film http://localhost:3000 "open /" "see Cart"`

use alibi_evidence::{Act, walk};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, home, steps @ ..] = &args[..] else {
        return Err("Give the file to write, the address and the steps".into());
    };
    let steps: Option<Vec<Act>> = steps.iter().map(|s| Act::parse(s)).collect();
    let steps = steps.ok_or("One of the steps cannot be read")?;
    let film = walk(&steps, Some(home), &std::env::temp_dir())?;
    println!("{}", film.account());
    std::fs::write(out, film.to_bytes()).map_err(|e| e.to_string())
}
