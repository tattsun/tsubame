//! The knobs of the display policy, the named presets, and the one-line text
//! form both are written in.

use std::fmt;
use std::time::Duration;

/// What is shown for text no verification has covered yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tail {
    /// The dictionary lane's draft, at once.
    Draft,
    /// The kana as typed, until a verification covers it or
    /// [`Config::patience`] runs out.
    Kana,
    /// The draft for words the dictionary lane is sure of, kana for the
    /// others (which then wait like [`Tail::Kana`]). A word is sure when no
    /// conversion that writes it differently costs less than `margin` more
    /// than the best one (dictionary cost units; see
    /// [`CONFIDENCE_CANDIDATES`](super::CONFIDENCE_CANDIDATES)).
    Confident {
        /// The cost margin.
        margin: i32,
    },
}

/// What to do with a verification that answers an older reading than the
/// one on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stale {
    /// Ignore it.
    Drop,
    /// Use the words of it that lie before the point where the reading has
    /// changed since. The word touching that point may still be growing: it
    /// is used only as [`Config::keep_last_word`] allows.
    Salvage,
}

/// How live conversion behaves. Every field can be set on its own; the
/// [presets](Config::preset) are starting points.
///
/// In text form (see [`Config::parse`]) a configuration is a preset name
/// followed by `key=value` pairs, for example `steady,pause=250,window=off`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// What unverified text shows. `tail=draft|kana|confident:<margin>`.
    pub tail: Tail,
    /// The longest a word waits as kana for a verification before its draft
    /// is shown after all, counted from the moment the other rules would
    /// have let the draft show (so it does not depend on how fast the user
    /// types). `None` waits for ever, which only makes sense with a model
    /// that always answers. Without a model nothing waits.
    /// `patience=<ms>|off`.
    pub patience: Option<Duration>,
    /// Keep this many words at the cursor in kana while the user is typing.
    /// The word being typed is the one most likely to turn into another
    /// word with the next key, and the one before it is the one the model
    /// most often changes its mind about. A word converts once this many
    /// words follow it, or the user pauses, or asks ([`Live::flush`]).
    /// 0 converts everything at once. `hold=<words>`.
    ///
    /// [`Live::flush`]: super::Live::flush
    pub hold: usize,
    /// A word is shown converted only after its boundaries have stood while
    /// this many more kana were typed: what looks like a word and the start
    /// of the next is often one longer word, half typed (`へい|め` on the way
    /// to `へいめん`). 0 shows words as soon as the other rules allow. Like
    /// `hold`, it lapses when the user pauses. `settle=<n>`.
    pub settle: usize,
    /// The user counts as having paused after this long without a key.
    /// `pause=<ms>`.
    pub pause: Duration,
    /// A reading shorter than this many kana is never converted on its own
    /// (a lone `は` stays `は`). `min=<n>`.
    pub min_chars: usize,
    /// Drafts keep to the words earlier verifications settled, instead of
    /// starting from the dictionary's own best every time. `keep=on|off`.
    pub keep_verified: bool,
    /// The word a verification ends with touches the cursor, and the next
    /// key may make it another word. On, it is kept after that key if the
    /// draft still ends a word where it ended (and so shows as the model
    /// read it); off, it is the dictionary's again until the next
    /// verification. Needs `keep`. `keep-last=on|off`.
    pub keep_last_word: bool,
    /// Converted text that ends this many kana or more before the end of the
    /// reading is frozen: nothing changes it any more except the user.
    /// `window=<n>|off`.
    pub freeze_window: Option<usize>,
    /// Converted text that has been on screen unchanged for this long is
    /// frozen. `freeze-after=<ms>|off`.
    pub freeze_after: Option<Duration>,
    /// Verified text is frozen as soon as another word follows it: the model
    /// does not get to change its mind when more context arrives.
    /// `freeze-verified=on|off`.
    pub freeze_verified: bool,
    /// Whether [`Config::freeze_window`] and [`Config::freeze_after`] also
    /// freeze text that no verification has covered. Off, a slow model can
    /// still correct an old draft (far behind the cursor); on, an old draft
    /// stays as it is, right or wrong.
    /// `freeze-unverified=on|off`.
    pub freeze_unverified: bool,
    /// What to do with a late verification. `stale=drop|salvage`.
    pub stale: Stale,
    /// Whether a new key interrupts a verification that is running. On, the
    /// model only ever works on the current reading, and a typist faster
    /// than the model gets no result until they pause. Off, a running
    /// verification finishes and the newest reading is next; with
    /// `stale=salvage` its result is still used. `interrupt=on|off`.
    pub interrupt: bool,
    /// The longest one verification request may run before it has to hand
    /// back what it has. The policy asks again while the reading stands, so
    /// a long text is verified in slices and each slice is shown.
    /// `budget=<ms>|off`.
    pub budget: Option<Duration>,
    /// Keys that come in less than this apart, three or more in a row, are
    /// a burst: nobody types that fast, so it is a paste, a tool typing for
    /// the user, or keys that piled up while the machine was busy.
    /// While a burst lasts, what it typed stays kana and no verification is
    /// ordered per key; when the keys have stopped for three times this
    /// long, one verification is ordered for the whole reading and the
    /// other rules take over again. `burst=<ms>|off`.
    pub burst: Option<Duration>,
    /// Whether the caller may adapt [`Config::patience`] and
    /// [`Config::pause`] to how fast the model answers and the user types on
    /// this machine ([`Tuner`](super::Tuner)). The values above are then
    /// where the adaptation starts from. `adapt=on|off`.
    pub adapt: bool,
}

/// The names [`Config::preset`] knows, the recommended one first.
pub const PRESETS: [&str; 5] = ["steady", "eager", "calm", "held", "raw"];

impl Default for Config {
    /// The recommended preset, `steady`.
    fn default() -> Self {
        Config::steady()
    }
}

impl Config {
    /// **steady**, the recommended default: a word converts when the next
    /// one is begun (or the user pauses), and it is shown as the model read
    /// it; if the model has not answered within 150 ms the dictionary's
    /// draft is shown instead and corrected when the answer comes. Verified
    /// text a dozen kana or more before the end no longer moves.
    pub fn steady() -> Config {
        Config {
            tail: Tail::Kana,
            patience: Some(Duration::from_millis(150)),
            hold: 1,
            settle: 0,
            pause: Duration::from_millis(350),
            min_chars: 2,
            keep_verified: true,
            keep_last_word: false,
            freeze_window: Some(12),
            freeze_after: None,
            freeze_verified: false,
            freeze_unverified: false,
            stale: Stale::Salvage,
            interrupt: false,
            budget: Some(Duration::from_millis(150)),
            burst: Some(Duration::from_millis(15)),
            adapt: true,
        }
    }

    /// **eager**: everything converts at once, the word being typed
    /// included, from the dictionary's draft. The quickest to show kanji,
    /// and the one that rewrites the most next to the cursor.
    pub fn eager() -> Config {
        Config {
            tail: Tail::Draft,
            hold: 0,
            min_chars: 1,
            keep_last_word: true,
            ..Config::steady()
        }
    }

    /// **calm**: like `steady`, but a word converts only when two more have
    /// been begun. By then the model has nearly always made up its mind, so
    /// what appears hardly ever changes; it appears about twice as late.
    pub fn calm() -> Config {
        Config {
            hold: 2,
            ..Config::steady()
        }
    }

    /// **held**: the draft on every key, kept to the verified words, nothing
    /// frozen, a new key interrupts the model. A baseline to measure the
    /// presets above against.
    pub fn held() -> Config {
        Config {
            tail: Tail::Draft,
            patience: None,
            hold: 0,
            settle: 0,
            pause: Duration::from_millis(350),
            min_chars: 1,
            keep_verified: true,
            keep_last_word: false,
            freeze_window: None,
            freeze_after: None,
            freeze_verified: false,
            freeze_unverified: false,
            stale: Stale::Drop,
            interrupt: true,
            budget: None,
            burst: None,
            adapt: false,
        }
    }

    /// **raw**: the two lanes shown as they come: the dictionary's own
    /// draft on every key, replaced by the verified result when it lands.
    /// The other baseline: a verified word is not kept past the next key.
    pub fn raw() -> Config {
        Config {
            keep_verified: false,
            ..Config::held()
        }
    }

    /// The preset called `name`, if there is one.
    pub fn preset(name: &str) -> Option<Config> {
        match name {
            "steady" => Some(Config::steady()),
            "eager" => Some(Config::eager()),
            "calm" => Some(Config::calm()),
            "held" => Some(Config::held()),
            "raw" => Some(Config::raw()),
            _ => None,
        }
    }

    /// Reads a configuration from its text form: a preset name, `key=value`
    /// pairs, or both, separated by commas. Pairs change the preset named
    /// before them (`steady` if none is). The keys are listed with the
    /// fields of [`Config`]; [`Config`]'s `Display` writes the same form.
    pub fn parse(spec: &str) -> Result<Config, String> {
        let mut config = Config::default();
        for (index, part) in spec
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .enumerate()
        {
            let Some((key, value)) = part.split_once('=') else {
                if index > 0 {
                    return Err(format!(
                        "`{part}`: a preset name can only come first; settings are `key=value`"
                    ));
                }
                config = Config::preset(part).ok_or_else(|| {
                    format!("unknown preset `{part}` (presets: {})", PRESETS.join(", "))
                })?;
                continue;
            };
            config.set(key.trim(), value.trim())?;
        }
        Ok(config)
    }

    /// Sets one field from its text form.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let bad = || format!("`{key}={value}`: not a value for `{key}`");
        let switch = || match value {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(format!("`{key}={value}`: expected `on` or `off`")),
        };
        let millis = || -> Result<Option<Duration>, String> {
            if value == "off" {
                return Ok(None);
            }
            value
                .parse::<u64>()
                .map(|ms| Some(Duration::from_millis(ms)))
                .map_err(|_| format!("`{key}={value}`: expected milliseconds or `off`"))
        };
        match key {
            "tail" => {
                self.tail = match value {
                    "draft" => Tail::Draft,
                    "kana" => Tail::Kana,
                    other => {
                        let margin = other
                            .strip_prefix("confident:")
                            .and_then(|m| m.parse::<i32>().ok())
                            .filter(|m| *m >= 0)
                            .ok_or_else(|| {
                                format!(
                                    "`{key}={value}`: expected `draft`, `kana` or `confident:<margin>`"
                                )
                            })?;
                        Tail::Confident { margin }
                    }
                }
            }
            "patience" => self.patience = millis()?,
            "hold" => self.hold = value.parse().map_err(|_| bad())?,
            "settle" => self.settle = value.parse().map_err(|_| bad())?,
            "pause" => self.pause = millis()?.ok_or_else(bad)?,
            "min" => self.min_chars = value.parse().map_err(|_| bad())?,
            "keep" => self.keep_verified = switch()?,
            "keep-last" => self.keep_last_word = switch()?,
            "window" => {
                self.freeze_window = match value {
                    "off" => None,
                    n => Some(n.parse().map_err(|_| bad())?),
                }
            }
            "freeze-after" => self.freeze_after = millis()?,
            "freeze-verified" => self.freeze_verified = switch()?,
            "freeze-unverified" => self.freeze_unverified = switch()?,
            "stale" => {
                self.stale = match value {
                    "drop" => Stale::Drop,
                    "salvage" => Stale::Salvage,
                    _ => return Err(format!("`{key}={value}`: expected `drop` or `salvage`")),
                }
            }
            "interrupt" => self.interrupt = switch()?,
            "budget" => self.budget = millis()?,
            "burst" => self.burst = millis()?.filter(|time| !time.is_zero()),
            "adapt" => self.adapt = switch()?,
            _ => {
                return Err(format!(
                    "unknown setting `{key}` (settings: tail, patience, hold, settle, pause, min, keep, \
                     keep-last, window, freeze-after, freeze-verified, freeze-unverified, stale, \
                     interrupt, budget, burst, adapt)"
                ));
            }
        }
        Ok(())
    }
}

/// The text form that [`Config::parse`] reads, every field spelled out.
impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let switch = |on: bool| if on { "on" } else { "off" };
        let millis = |time: Option<Duration>| match time {
            Some(time) => time.as_millis().to_string(),
            None => "off".to_string(),
        };
        match self.tail {
            Tail::Draft => write!(f, "tail=draft")?,
            Tail::Kana => write!(f, "tail=kana")?,
            Tail::Confident { margin } => write!(f, "tail=confident:{margin}")?,
        }
        write!(f, ",patience={}", millis(self.patience))?;
        write!(f, ",hold={}", self.hold)?;
        write!(f, ",settle={}", self.settle)?;
        write!(f, ",pause={}", self.pause.as_millis())?;
        write!(f, ",min={}", self.min_chars)?;
        write!(f, ",keep={}", switch(self.keep_verified))?;
        write!(f, ",keep-last={}", switch(self.keep_last_word))?;
        match self.freeze_window {
            Some(n) => write!(f, ",window={n}")?,
            None => write!(f, ",window=off")?,
        }
        write!(f, ",freeze-after={}", millis(self.freeze_after))?;
        write!(f, ",freeze-verified={}", switch(self.freeze_verified))?;
        write!(f, ",freeze-unverified={}", switch(self.freeze_unverified))?;
        write!(
            f,
            ",stale={}",
            match self.stale {
                Stale::Drop => "drop",
                Stale::Salvage => "salvage",
            }
        )?;
        write!(f, ",interrupt={}", switch(self.interrupt))?;
        write!(f, ",budget={}", millis(self.budget))?;
        write!(f, ",burst={}", millis(self.burst))?;
        write!(f, ",adapt={}", switch(self.adapt))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_survives_its_text_form() {
        for name in PRESETS {
            let preset = Config::preset(name).unwrap();
            assert_eq!(Config::parse(name).unwrap(), preset, "{name}");
            assert_eq!(
                Config::parse(&preset.to_string()).unwrap(),
                preset,
                "{name}"
            );
        }
        assert_eq!(Config::parse("").unwrap(), Config::default());
        assert_eq!(Config::default(), Config::steady());
        assert!(Config::preset("nope").is_none());
    }

    #[test]
    fn settings_change_the_preset_before_them() {
        let config = Config::parse("calm, pause=200 ,window=off,tail=confident:1500").unwrap();
        assert_eq!(config.pause, Duration::from_millis(200));
        assert_eq!(config.freeze_window, None);
        assert_eq!(config.tail, Tail::Confident { margin: 1500 });
        // Everything else is calm's.
        assert_eq!(config.patience, Config::calm().patience);

        let config = Config::parse("budget=off,interrupt=on,stale=drop,hold=0").unwrap();
        assert_eq!(config.budget, None);
        assert!(config.adapt && config.burst.is_some());
        assert!(config.interrupt && config.hold == 0);
        assert_eq!(config.stale, Stale::Drop);
        assert_eq!(config.tail, Config::steady().tail);

        let config = Config::parse("held,burst=20,adapt=on").unwrap();
        assert_eq!(config.burst, Some(Duration::from_millis(20)));
        assert!(config.adapt);
        assert!(!Config::held().adapt && Config::held().burst.is_none());
        assert_eq!(Config::parse("burst=0").unwrap().burst, None);
    }

    #[test]
    fn mistakes_are_named() {
        for (spec, needle) in [
            ("fast", "unknown preset"),
            ("steady,calm", "can only come first"),
            ("speed=3", "unknown setting"),
            ("pause=off", "not a value"),
            ("pause=soon", "milliseconds"),
            ("keep=yes", "`on` or `off`"),
            ("tail=confident", "confident:<margin>"),
            ("tail=confident:-1", "confident:<margin>"),
            ("hold=on", "not a value"),
            ("stale=keep", "`drop` or `salvage`"),
            ("window=-1", "not a value"),
            ("burst=fast", "milliseconds"),
            ("adapt=1", "`on` or `off`"),
        ] {
            let error = Config::parse(spec).unwrap_err();
            assert!(error.contains(needle), "{spec}: {error}");
        }
    }
}
