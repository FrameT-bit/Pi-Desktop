//! UTF-8-safe pacing and stable Markdown boundaries, independent of GTK.
use std::time::Duration;

pub const FRAME_MS: u64 = 32;
const LOOKAHEAD: usize = 24;
const MAX_HOLD: Duration = Duration::from_millis(180);
// A ten-frame (320 ms) quadratic acceleration, shared by prose and thoughts.
const EASE_IN_FRAMES: usize = 10;

#[derive(Default)]
pub struct Pacer {
    frame: usize,
    peak: usize,
}

impl Pacer {
    pub fn reveal_end(&mut self, text: &str, shown: usize, idle: Duration, smooth: bool) -> usize {
        if !smooth {
            *self = Self::default();
            return text.len();
        }
        let remaining = &text[shown..];
        let chars = remaining.chars().count();
        let available = if idle >= MAX_HOLD { chars } else { chars.saturating_sub(LOOKAHEAD) };
        if available == 0 { return shown; }
        self.frame = (self.frame + 1).min(EASE_IN_FRAMES);
        self.peak = self.peak.max(available.div_ceil(6).clamp(1, 512));
        let step = (self.peak * self.frame * self.frame / (EASE_IN_FRAMES * EASE_IN_FRAMES))
            .max(1).min(available);
        let end = shown + remaining.char_indices().nth(step).map_or(remaining.len(), |(i, _)| i);
        if end == text.len() { *self = Self::default(); }
        end
    }
}

pub fn stable_end(text: &str) -> usize {
    let mut fenced = false;
    let mut offset = 0;
    let mut stable = 0;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") { fenced = !fenced; }
        offset += line.len();
        if !fenced && line.trim().is_empty() && line.ends_with('\n') {
            stable = offset;
        }
    }
    stable
}

pub fn thought_subject(text: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let line = line.trim();
        let subject = line.strip_prefix("**").and_then(|s| s.strip_suffix("**"))
            .or_else(|| line.strip_prefix("## "))
            .or_else(|| line.strip_prefix("# "))?;
        let subject = subject.trim();
        (!subject.is_empty() && subject.chars().count() <= 160).then(|| subject.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacing_preserves_unicode_and_flushes_short_stalled_replies() {
        for text in ["short", "🤔漢字ação ".repeat(200).as_str(), ""] {
            let mut shown = 0;
            let mut pacer = Pacer::default();
            for _ in 0..1000 {
                let next = pacer.reveal_end(text, shown, MAX_HOLD, true);
                assert!(next >= shown && text.is_char_boundary(next));
                shown = next;
                if shown == text.len() { break; }
            }
            assert_eq!(shown, text.len());
        }
        let mut pacer = Pacer::default();
        assert_eq!(pacer.reveal_end("short", 0, Duration::ZERO, true), 0);
        assert_eq!(pacer.reveal_end("short", 0, Duration::ZERO, false), 5);
    }

    #[test]
    fn ease_in_accelerates_and_restarts_after_a_drained_burst() {
        let text = "a".repeat(10_000);
        let mut pacer = Pacer::default();
        let mut shown = 0;
        let mut steps = Vec::new();
        for _ in 0..EASE_IN_FRAMES {
            let end = pacer.reveal_end(&text, shown, MAX_HOLD, true);
            steps.push(end - shown);
            shown = end;
        }
        assert!(steps.windows(2).all(|pair| pair[1] > pair[0]), "{steps:?}");
        assert_eq!(steps.last(), Some(&512));
        while shown < text.len() { shown = pacer.reveal_end(&text, shown, MAX_HOLD, true); }
        assert_eq!(pacer.reveal_end(&text, 0, MAX_HOLD, true), steps[0]);
    }

    #[test]
    fn never_commit_an_open_fence_or_a_partial_table() {
        let prefix = "# Heading\n\n";
        assert_eq!(stable_end(&format!("{prefix}```rust\n\nlet x = 1;\n")), prefix.len());
        assert_eq!(stable_end("a | b\n--- | ---\n1 | 2"), 0);
        assert_eq!(stable_end("```\nx\n```\n\nrest"), 11);
    }

    #[test]
    fn latest_reported_thought_survives_partial_next_heading() {
        let text = "**Creating temporary proof script**\n\nDetails.\n\n**Checking thinking clamp behavior**";
        assert_eq!(thought_subject(text).as_deref(), Some("Checking thinking clamp behavior"));
        assert_eq!(thought_subject(&format!("{text}\n\n**Next parti")).as_deref(), Some("Checking thinking clamp behavior"));
        assert_eq!(thought_subject("No reported summary."), None);
    }

    #[test]
    fn long_stream_commits_blocks_without_reprocessing_history() {
        let block = "**ação** and `code`.\n\n";
        let text = block.repeat(10_000);
        let mut committed = 0;
        let mut scanned = 0;
        for end in text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())) {
            if end % 127 != 0 && end != text.len() { continue; }
            let suffix = &text[committed..end];
            scanned += suffix.len();
            committed += stable_end(suffix);
        }
        assert_eq!(committed, text.len());
        assert!(scanned < text.len() * 2, "{scanned}");
    }
}
