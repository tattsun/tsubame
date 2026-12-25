//! Command-line options of the neural lane, and opening a verifier from them.

use std::sync::Arc;

use crate::args::{Args, Opt, flag, value};
use tsubame_core::Dictionary;
use tsubame_neural::{
    DEFAULT_MODEL, ModelSpec, PromptFormat, Scorer, Verifier, VerifyOptions, admit::Admission,
};

/// Options shared by every command that can run the neural lane.
pub const OPTIONS: [Opt; 18] = [
    flag("neural"),
    value("model", Some('m')),
    value("model-name", None),
    value("model-sha256", None),
    value("model-format", None),
    value("threads", None),
    value("gpu-layers", None),
    value("inference-limit", None),
    value("min-margin", None),
    value("proper-margin", None),
    value("full-name-margin", None),
    flag("no-carry"),
    value("carry-stop", None),
    flag("no-admit"),
    flag("no-rollback"),
    value("settled-kana", None),
    value("time-budget", None),
    value("context-chars", None),
];

pub const USAGE: &str = "\
NEURAL LANE OPTIONS (convert, bench accuracy, bench typing):
        --neural              Verify the dictionary lane's draft with the model
    -m, --model <FILE>        Model file [default: $TSUBAME_MODEL or data/models/<name>.gguf]
        --model-name <NAME>   A model from models.lock [default: zenz-v3.2-small]
        --model-sha256 <HEX>  Load a model that is not in models.lock, if it has this digest
        --model-format <F>    Prompt format of such a model: zenz-v1, zenz-v2, zenz-v3
        --threads <N>         Inference threads [default: logical cores, at most 4]
        --gpu-layers <N>      Layers to offload to a GPU backend, -1 for all; no
                              effect in a build without one, which is every
                              build at present [default: 0]
        --inference-limit <N> Forward passes over a draft per request [default: 8]
        --min-margin <X>      Ignore disagreements weaker than X nats [default: 1]
        --proper-margin <X>   The same for a word the dictionary has only as the
                              name of a place, an organisation or a thing (not
                              a person); `never` to keep every such name, `off`
                              for the --min-margin [default: 3]
        --full-name-margin <X>  The same for a person's full name in the
                              dictionary (five kana or more; not a family name
                              or a given name alone) [default: never]
        --no-carry            Do not start from the previous keystroke's result
        --carry-stop <X>      Carry it only up to the first word the model objected
                              to by X nats and that stayed; `never` [default: 1]
        --no-admit            Never accept a word the dictionary does not have
        --no-rollback         At a dead end, keep the constraints that led to it
        --settled-kana <N>    Remember a dead end for later keys only if it lies N
                              kana before the end of the reading; `never` [default: 12]
        --time-budget <MS>    Start no forward pass after this long [default: none]
        --context-chars <N>   Characters before the cursor the model is shown
                              [default: 40]
";

/// Any scorer, behind one type.
pub type AnyScorer = Box<dyn Scorer + Send>;

/// Parsed neural-lane options.
#[derive(Debug, Clone)]
// Without the runtime compiled in, the model is never opened.
#[cfg_attr(not(feature = "neural"), allow(dead_code))]
pub struct Config {
    pub model_path: String,
    pub spec: ModelSpec,
    pub threads: Option<usize>,
    /// Characters of left context the model is shown, if not the default.
    pub context_chars: Option<usize>,
    pub gpu_layers: i32,
    pub verify: VerifyOptions,
}

impl Config {
    /// `None` unless `--neural` was given.
    pub fn from_args(args: &Args) -> Result<Option<Config>, String> {
        if !args.flag("neural") {
            for name in [
                "model",
                "model-name",
                "model-sha256",
                "inference-limit",
                "context-chars",
            ] {
                if args.get(name).is_some() {
                    return Err(format!("`--{name}` needs `--neural`"));
                }
            }
            return Ok(None);
        }
        let spec = match args.get("model-sha256") {
            Some(digest) => {
                let format = args.get("model-format").unwrap_or("zenz-v3");
                let format = PromptFormat::from_name(format)
                    .ok_or_else(|| format!("unknown `--model-format` `{format}`"))?;
                ModelSpec::custom(args.get("model-name").unwrap_or("custom"), format, digest)
                    .map_err(|e| format!("`--model-sha256`: {e}"))?
            }
            None => {
                let name = args.get("model-name").unwrap_or(DEFAULT_MODEL);
                ModelSpec::named(name).ok_or_else(|| {
                    format!(
                        "`{name}` is not in models.lock; to use another model give its \
                         `--model` file and `--model-sha256`"
                    )
                })?
            }
        };
        let model_path = args
            .get("model")
            .map(str::to_string)
            .or_else(|| std::env::var("TSUBAME_MODEL").ok())
            .unwrap_or_else(|| format!("data/models/{}", spec.file_name()));
        let threads = match args.get("threads") {
            None => None,
            Some(_) => Some(args.number("threads", 1)?.max(1)),
        };
        let context_chars = match args.get("context-chars") {
            None => None,
            Some(_) => Some(args.number("context-chars", 40)?),
        };
        let gpu_layers = match args.get("gpu-layers") {
            None => 0,
            Some(text) => text
                .parse::<i32>()
                .map_err(|_| format!("`--gpu-layers` expects a number, got `{text}`"))?,
        };
        let mut verify = VerifyOptions::default();
        verify.inference_limit = args
            .number("inference-limit", verify.inference_limit)?
            .max(1);
        if let Some(text) = args.get("min-margin") {
            verify.min_margin = text
                .parse::<f32>()
                .ok()
                .filter(|x| x.is_finite() && *x >= 0.0)
                .ok_or_else(|| format!("`--min-margin` expects a number >= 0, got `{text}`"))?;
        }
        verify.proper_margin = name_margin(args, "proper-margin", &verify, verify.proper_margin)?;
        verify.full_name_margin =
            name_margin(args, "full-name-margin", &verify, verify.full_name_margin)?;
        verify.carry = !args.flag("no-carry");
        match args.get("carry-stop") {
            None => {}
            Some("never") => verify.carry_stop = f32::INFINITY,
            Some(text) => {
                verify.carry_stop = text
                    .parse::<f32>()
                    .ok()
                    .filter(|x| x.is_finite() && *x >= 0.0)
                    .ok_or_else(|| {
                        format!("`--carry-stop` expects a number >= 0 or `never`, got `{text}`")
                    })?;
            }
        }
        verify.rollback = !args.flag("no-rollback");
        match args.get("settled-kana") {
            None => {}
            Some("never") => verify.settled_kana = usize::MAX,
            Some(_) => verify.settled_kana = args.number("settled-kana", 12)?,
        }
        if args.get("time-budget").is_some() {
            verify.time_budget = Some(std::time::Duration::from_millis(
                args.number("time-budget", 0)? as u64,
            ));
        }
        if args.flag("no-admit") {
            verify.admission = Admission::OFF;
        }
        Ok(Some(Config {
            model_path,
            spec,
            threads,
            context_chars,
            gpu_layers,
            verify,
        }))
    }

    /// One line for benchmark headers.
    pub fn describe(&self) -> String {
        let context = match self.context_chars {
            Some(chars) => format!(", left context {chars} characters"),
            None => String::new(),
        };
        format!(
            "{} ({}), inference limit {}, min margin {}, proper-noun margin {}, \
             full-name margin {}{context}",
            self.spec.name,
            self.spec.format.name(),
            self.verify.inference_limit,
            self.verify.min_margin,
            margin_text(self.verify.proper_margin),
            margin_text(self.verify.full_name_margin)
        )
    }
}

/// A margin as the options write it.
fn margin_text(margin: f32) -> String {
    if margin.is_finite() {
        margin.to_string()
    } else {
        "never".to_string()
    }
}

/// The margin of `--proper-margin` or `--full-name-margin`: a number,
/// `never` (such a name is never changed) or `off` (`--min-margin`, as for
/// any other word); `default` if the option is not given.
fn name_margin(
    args: &Args,
    name: &str,
    verify: &VerifyOptions,
    default: f32,
) -> Result<f32, String> {
    match args.get(name) {
        None => Ok(default),
        Some("never") => Ok(f32::INFINITY),
        Some("off") => Ok(verify.min_margin),
        Some(text) => text
            .parse::<f32>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 0.0)
            .ok_or_else(|| {
                format!("`--{name}` expects a number >= 0, `never` or `off`, got `{text}`")
            }),
    }
}

#[cfg(feature = "neural")]
mod backend {
    use super::*;
    use tsubame_infer::{LlamaOptions, LlamaScorer};

    pub fn options(config: &Config) -> LlamaOptions {
        let mut options = LlamaOptions {
            gpu_layers: config.gpu_layers,
            ..LlamaOptions::default()
        };
        if let Some(threads) = config.threads {
            options.threads = threads;
        }
        if let Some(chars) = config.context_chars {
            options.left_context_chars = chars;
        }
        options
    }

    /// Loads the model. Fails if the file is not the one the spec names.
    pub fn load(config: &Config) -> Result<LlamaScorer, String> {
        LlamaScorer::load(
            std::path::Path::new(&config.model_path),
            &config.spec,
            options(config),
        )
        .map_err(|e| {
            format!(
                "{}: {e}\n(download the model with scripts/fetch-model.sh, see docs/development.md)",
                config.model_path
            )
        })
    }

    pub fn describe() -> String {
        format!(
            "llama.cpp {} | {}",
            &tsubame_infer::llama::llama_commit()
                [..12.min(tsubame_infer::llama::llama_commit().len())],
            tsubame_infer::llama::system_info()
        )
    }
}

#[cfg(feature = "neural")]
pub use backend::{describe as describe_backend, load as load_scorer};

#[cfg(not(feature = "neural"))]
pub fn load_scorer(_config: &Config) -> Result<tsubame_neural::OracleScorer, String> {
    Err(
        "this binary was built without the neural lane; rebuild with `--features neural` \
         (see docs/development.md)"
            .to_string(),
    )
}

#[cfg(not(feature = "neural"))]
pub fn describe_backend() -> String {
    "not built".to_string()
}

/// A verifier over the model the options name.
pub fn open(config: &Config, dict: &Arc<Dictionary>) -> Result<Verifier<AnyScorer>, String> {
    let scorer: AnyScorer = Box::new(load_scorer(config)?);
    Ok(Verifier::new(
        Arc::clone(dict),
        scorer,
        config.verify.clone(),
    ))
}
