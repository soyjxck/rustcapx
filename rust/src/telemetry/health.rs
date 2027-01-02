//! Why a recording lacks readings, in words for its user.
//!
//! Nobody has to hear about a source that works. One that does not gets a single warning, however
//! many of its sensors are missing:
//!
//! - **An outage** is a time in which a source was asked for values and told none, if it lasted
//!   longer than one has to be patient with it. A shorter one is a gap in the tracks and nothing
//!   else. So is a time in which nobody asked, because the PC slept.
//! - **The end** of a source is always worth a warning: this PC does not have what it needs, or its
//!   thread panicked.
//! - **NVML** is missing on a PC without an NVIDIA card, where Windows tells about the GPUs. That
//!   is as it should be. It only gets a word if there is such a card, or if Windows tells nothing
//!   about a GPU either.
//! - **One of several devices** can be silent while others answer. That is an outage of its own, with
//!   the number of the device. A time in which none of them answers is an outage of the source.
//!
//! The warnings are about a whole recording and come at its end. While it goes on, the status says
//! what is wrong at that moment, in the same way. All of it is made of the words in this file and
//! of numbers. What a panic says is not repeated, because that can be the path of a file.

use super::gpu::Refusal;
use std::fmt;

/// Why a source has no values. As text it is a sentence for the user, without its period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cause {
    /// It was asked and has not answered yet.
    NoAnswer,
    /// It answered without a value.
    Failed,
    /// It took so long that nobody knows when its values were true.
    Late,
    /// The idle time of the CPU has not moved yet, which looks like a full load.
    StandsStill,
    /// Windows does not have its counters, or they are switched off or damaged.
    NoCounters,
    /// Windows answers, but knows no GPU that works or has memory in use.
    NoGpu,
    /// A mistake in this program ended its thread.
    Crashed,
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoAnswer => "Windows or a driver did not answer",
            Self::Failed => "Windows or a driver could not read them",
            Self::Late => "Windows or a driver took too long to read them",
            Self::StandsStill => {
                "Windows counted no idle time, so its counter stands still or the load was full \
                 all the time"
            }
            Self::NoCounters => "Windows has no working performance counter for them",
            Self::NoGpu => "Windows reports no GPU at work",
            Self::Crashed => "Reading them hit an unexpected error in this program",
        })
    }
}

/// How a source did so far.
pub(super) struct Health {
    /// Since when it was asked without telling a value. None if its last answer had one.
    silent_s: Option<f64>,
    /// Why, as far as its last answer tells.
    cause: Cause,
    outage: Option<Outage>,
    /// Why its thread ended before the recording did.
    ended: Option<Cause>,
    /// Why Windows tells about the GPUs instead of NVML.
    pub refusal: Option<Refusal>,
    /// From when on its tracks are complete, if they had to lose older samples.
    pub kept_s: Option<f64>,
}

/// All outages of a source together.
struct Outage {
    seconds: f64,
    /// That of the last one.
    cause: Cause,
}

impl Health {
    /// Of a source that is about to be opened. It is silent from second 0 until its first value.
    pub fn new() -> Self {
        Self {
            silent_s: Some(0.0),
            cause: Cause::NoAnswer,
            outage: None,
            ended: None,
            refusal: None,
            kept_s: None,
        }
    }

    /// Of something that nobody misses until it is asked.
    pub fn quiet() -> Self {
        Self {
            silent_s: None,
            ..Self::new()
        }
    }

    /// The source is asked for values.
    pub fn ask(&mut self, now_s: f64) {
        if self.silent_s.is_none() {
            self.silent_s = Some(now_s);
            self.cause = Cause::NoAnswer;
        }
    }

    /// It told values, which are about the time from `since_s` on.
    pub fn answer(&mut self, since_s: f64, patience_s: f64) {
        self.end_silence(since_s, patience_s);
    }

    /// It has nothing to tell, and that is as it should be.
    pub fn excuse(&mut self) {
        self.silent_s = None;
    }

    /// It told none, and this is why.
    pub fn blame(&mut self, cause: Cause) {
        self.cause = cause;
    }

    /// Its thread is done before the recording is.
    pub fn end(&mut self, cause: Cause) {
        self.ended = Some(cause);
    }

    /// The recording is over. `is_waiting` tells whether the thread of the source has not come back
    /// from its last question, although it was told to end.
    pub fn finish(&mut self, end_s: f64, patience_s: f64, is_waiting: bool) {
        if is_waiting {
            self.cause = Cause::NoAnswer;
        }
        self.end_silence(end_s, patience_s);
    }

    fn end_silence(&mut self, end_s: f64, patience_s: f64) {
        let Some(silent_s) = self.silent_s.take() else {
            return;
        };
        let seconds = end_s - silent_s;
        if seconds > patience_s {
            let before_s = self.outage.as_ref().map_or(0.0, |outage| outage.seconds);
            self.outage = Some(Outage {
                seconds: before_s + seconds,
                cause: self.cause,
            });
        }
    }

    /// What the user should know about a source at the end of the recording, mostly nothing.
    /// `has_readings` tells whether any of its sensors has a track.
    pub fn warnings(&self, name: &str, has_readings: bool) -> Vec<String> {
        let outage = self.outage.as_ref().map(|outage| {
            let event = format!("readings are missing for {:.0} s", outage.seconds);
            (event, outage.cause)
        });
        self.tell(name, has_readings, outage)
    }

    /// What is wrong with a source at `now_s` while the recording goes on, mostly nothing.
    ///
    /// An outage is in it for as long as it lasts, and the text about it stays the same. This only
    /// looks, so [`Self::warnings`] still has everything at the end.
    #[cfg(feature = "desktop")]
    pub fn status(
        &self,
        name: &str,
        has_readings: bool,
        now_s: f64,
        patience_s: f64,
    ) -> Vec<String> {
        let silence_s = self.silent_s.map_or(0.0, |since_s| now_s - since_s);
        let is_silent = silence_s > patience_s;
        let outage = is_silent.then(|| {
            let event = "readings are missing at the moment".to_owned();
            (event, self.cause)
        });
        self.tell(name, has_readings, outage)
    }

    /// Puts into words what is wrong. An outage comes with what it means for the readings, if there
    /// were any, and with its cause. It does not matter any more once the source is gone.
    fn tell(
        &self,
        name: &str,
        has_readings: bool,
        last_outage: Option<(String, Cause)>,
    ) -> Vec<String> {
        let end = |cause| ("readings stopped early".to_owned(), cause);
        let trouble = self.ended.map(end).or(last_outage);
        if let Some((_, cause)) = &trouble
            && !has_readings
        {
            // There are two ways to read a GPU, and then neither of them works.
            let nvml = self.refusal.map(|refusal| format!(" {refusal}."));
            let nvml = nvml.unwrap_or_default();
            return vec![format!("{name} readings are missing.{nvml} {cause}.")];
        }

        let mut warnings = Vec::new();
        if let Some(refusal) = self.refusal.filter(|refusal| refusal.is_fault()) {
            warnings.push(format!(
                "{refusal}. Temperature, power and clocks of the NVIDIA card are missing."
            ));
        }
        if let Some((event, cause)) = trouble {
            warnings.push(format!("{name} {event}. {cause}."));
        }
        warnings
    }
}

/// How one of several devices of a source did while the others answered.
pub(super) struct Device {
    /// What the warnings call it.
    name: String,
    health: Health,
    has_answered: bool,
}

impl Device {
    pub fn new(name: String) -> Self {
        Self {
            name,
            health: Health::quiet(),
            has_answered: false,
        }
    }

    /// It was asked at `asked_s`, and others have answered. `silence` tells why it has not. None if
    /// it has as well.
    pub fn hear(&mut self, asked_s: f64, silence: Option<Cause>, patience_s: f64) {
        match silence {
            None => {
                self.has_answered = true;
                self.health.answer(asked_s, patience_s);
            }
            Some(cause) => {
                self.health.ask(asked_s);
                self.health.blame(cause);
            }
        }
    }

    /// What the user should know about it after a recording that ended at `end_s`.
    pub fn warnings(&mut self, end_s: f64, patience_s: f64) -> Vec<String> {
        self.health.finish(end_s, patience_s, false);
        self.health.warnings(&self.name, self.has_answered)
    }

    /// What is wrong with it at `now_s`.
    #[cfg(feature = "desktop")]
    pub fn status(&self, now_s: f64, patience_s: f64) -> Vec<String> {
        let Self {
            name,
            health,
            has_answered,
        } = self;
        health.status(name, *has_answered, now_s, patience_s)
    }
}

/// The warning about a recording whose tracks are only complete from a time on.
pub(super) fn too_long(kept_s: f64) -> String {
    let hours = kept_s / 3600.0;
    format!(
        "The recording is too long to keep all sensor readings. Those of its first {hours:.1} \
         hours are incomplete."
    )
}
