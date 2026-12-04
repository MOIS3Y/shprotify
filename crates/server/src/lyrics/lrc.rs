//! Convert LRC timestamps into sorted, playback-relative milliseconds.

use super::{LyricLine, MAX_LYRICS_BYTES};

/// Positive LRC offsets bring the text forward. Untimed metadata is ignored.
pub(super) fn parse(text: &str) -> Vec<LyricLine> {
    let mut result = Vec::new();
    let mut offset = 0i64;
    let mut bytes = 0;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut line = line.trim();
        if let Some(value) = line
            .strip_prefix("[offset:")
            .and_then(|v| v.strip_suffix(']'))
        {
            if let Ok(value) = value.trim().parse() {
                offset = value;
            }
            continue;
        }
        let mut times = Vec::new();
        while let Some((tag, rest)) = delimited(line, '[', ']') {
            let Some(time) = timestamp(tag) else { break };
            times.push(time);
            line = rest.trim_start();
        }
        if times.is_empty() {
            continue;
        }
        let text = without_inline_times(line);
        bytes += times.len() * text.len();
        if bytes > MAX_LYRICS_BYTES || result.len() + times.len() > 2_000 {
            return Vec::new();
        }
        result.extend(times.into_iter().map(|start_ms| LyricLine {
            start_ms,
            text: text.clone(),
        }));
    }
    for line in &mut result {
        line.start_ms = line.start_ms.saturating_sub(offset).max(0);
    }
    result.sort_by_key(|line| line.start_ms);
    result
}

fn delimited(value: &str, open: char, close: char) -> Option<(&str, &str)> {
    value.strip_prefix(open)?.split_once(close)
}

fn timestamp(value: &str) -> Option<i64> {
    let (minutes, seconds) = value.split_once(':')?;
    let (seconds, fraction) =
        seconds.split_once(['.', ':']).unwrap_or((seconds, ""));
    let minutes = number(minutes)?;
    let seconds = number(seconds)?;
    let millis = match fraction.len() {
        0 => 0,
        1..=3 => number(fraction)? * 10i64.pow(3 - fraction.len() as u32),
        _ => return None,
    };
    (seconds < 60).then_some(())?;
    minutes
        .checked_mul(60_000)?
        .checked_add(seconds * 1_000 + millis)
}

fn number(value: &str) -> Option<i64> {
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn without_inline_times(mut line: &str) -> String {
    let mut text = String::new();
    while let Some((before, after)) = line.split_once('<') {
        text.push_str(before);
        if let Some(end) = after.find(['<', '>'])
            && after.as_bytes()[end] == b'>'
            && timestamp(&after[..end]).is_some()
        {
            line = &after[end + 1..];
        } else {
            text.push('<');
            line = after;
        }
    }
    text.push_str(line);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bom_multiple_cues_inline_tags_and_offset() {
        let lines = parse(
            "\u{feff}[ti:Тест]\r\n[00:20][00:01.251]Припев\n\
             [broken]ignore\n[00:05.2]<00:05.200>Ку<00:05.31>плет\n\
             [00:01.251]Перевод\n[00:25.00]\n[offset:+250]",
        );
        assert_eq!(
            lines
                .iter()
                .map(|line| (line.start_ms, line.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (1001, "Припев"),
                (1001, "Перевод"),
                (4950, "Куплет"),
                (19750, "Припев"),
                (24750, ""),
            ],
        );
    }

    #[test]
    fn keeps_subsecond_precision_and_clamps_early_cues() {
        assert_eq!(parse("[00:00.1]A\n[offset:+250]")[0].start_ms, 0);
        assert_eq!(parse("[00:00.031]A\n[offset:-250]")[0].start_ms, 281);
        assert!(parse("[00:87.01]Invalid\n[00:2.x]Invalid").is_empty());
    }
}
