//! `tsubame-infer`: the inference process. Started by the engine host and
//! by nothing else; see `tsubame_infer::process`.

fn main() -> std::process::ExitCode {
    tsubame_infer::process::run(std::env::args().skip(1).collect())
}
