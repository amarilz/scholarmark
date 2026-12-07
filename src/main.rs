mod archive;
mod bibliography;
mod cli;
mod common;
mod html;
mod latex;
mod media;
mod output;
mod pandoc;
mod pipeline;
mod progress;
mod temp;

#[cfg(test)]
mod tests;

fn main() {
    if let Err(error) = pipeline::run() {
        eprintln!("Conversion failed: {error}");
        std::process::exit(1);
    }
}
