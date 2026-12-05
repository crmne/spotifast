use crate::util::strip_html;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Chapter {
    pub start_ms: u32,
    pub title: String,
}

pub(crate) fn parse(description: &str, duration_ms: u32) -> Vec<Chapter> {
    if duration_ms == 0 || description.is_empty() {
        return Vec::new();
    }

    inline_entries(description)
        .and_then(|entries| validate(&entries, duration_ms))
        .or_else(|| line_chapters(description, duration_ms))
        .unwrap_or_default()
}

pub(crate) fn parse_html(description: &str, duration_ms: u32) -> Vec<Chapter> {
    let mut with_breaks = String::with_capacity(description.len());
    for part in description.split_inclusive('>') {
        with_breaks.push_str(part);
        if let Some((_, tag)) = part.rsplit_once('<') {
            let name = tag
                .trim_start_matches('/')
                .split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
                .next()
                .unwrap_or_default();
            if ["br", "p", "div", "li"]
                .iter()
                .any(|block| name.eq_ignore_ascii_case(block))
            {
                with_breaks.push('\n');
            }
        }
    }
    let with_spaces = ["&nbsp;", "&#160;", "&#xa0;", "&#xA0;", "&#Xa0;", "&#XA0;"]
        .into_iter()
        .fold(with_breaks, |text, entity| text.replace(entity, "\u{a0}"));
    parse(&strip_html(&with_spaces), duration_ms)
}

fn line_chapters(text: &str, duration_ms: u32) -> Option<Vec<Chapter>> {
    let mut entries = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some((time, title)) = timestamp_prefix(line)
            && (title.is_empty() || title.starts_with(char::is_whitespace))
        {
            let title = title.trim();
            let unquoted = quoted_title(title)
                .filter(|(_, rest)| rest.is_empty())
                .map_or(title, |(title, _)| title);
            entries.push((time, unquoted));
        } else if !entries.is_empty() {
            if let Some(chapters) = validate(&entries, duration_ms) {
                return Some(chapters);
            }
            entries.clear();
        }
    }
    validate(&entries, duration_ms)
}

fn inline_entries(text: &str) -> Option<Vec<(&str, &str)>> {
    const HEADING: &[u8] = b"timestamps:";
    let heading = text
        .as_bytes()
        .windows(HEADING.len())
        .position(|window| window.eq_ignore_ascii_case(HEADING))?;
    let mut rest = text[heading + HEADING.len()..].trim_start();
    let mut entries = Vec::new();
    while let Some((time, after_time)) = timestamp_prefix(rest) {
        let (title, after_title) = quoted_title(after_time.trim_start())?;
        entries.push((time, title));
        rest = after_title.trim_start();
    }
    Some(entries)
}

fn quoted_title(text: &str) -> Option<(&str, &str)> {
    let opening = text.chars().next()?;
    let closing = match opening {
        '"' => '"',
        '“' => '”',
        _ => return None,
    };
    text[opening.len_utf8()..].split_once(closing)
}

fn timestamp_prefix(text: &str) -> Option<(&str, &str)> {
    let parenthesized = text.starts_with('(');
    let text = text.strip_prefix('(').unwrap_or(text);
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != ':')
        .unwrap_or(text.len());
    let (time, rest) = text.split_at(end);
    if !time.contains(':') {
        return None;
    }
    let rest = if parenthesized {
        rest.strip_prefix(')')?
    } else {
        rest
    };
    Some((time, rest))
}

fn timestamp_ms(time: &str) -> Option<u32> {
    fn clock_part(value: &str) -> Option<u32> {
        let number = value.parse::<u32>().ok()?;
        (value.len() == 2 && number < 60).then_some(number)
    }

    let (leading, seconds) = time.rsplit_once(':')?;
    let seconds = clock_part(seconds)?;
    let minutes = if let Some((hours, minutes)) = leading.split_once(':') {
        hours
            .parse::<u32>()
            .ok()?
            .checked_mul(60)?
            .checked_add(clock_part(minutes)?)?
    } else {
        leading.parse().ok()?
    };
    minutes
        .checked_mul(60)?
        .checked_add(seconds)?
        .checked_mul(1000)
}

fn validate(entries: &[(&str, &str)], duration_ms: u32) -> Option<Vec<Chapter>> {
    if entries.len() < 3 {
        return None;
    }
    let mut chapters = Vec::with_capacity(entries.len());
    let mut previous = None;
    for &(time, title) in entries {
        let start_ms = timestamp_ms(time)?;
        let title = title.trim();
        let ordered = match previous {
            Some(previous) => previous < start_ms,
            None => start_ms == 0,
        };
        if !ordered || start_ms >= duration_ms || title.is_empty() {
            return None;
        }
        chapters.push(Chapter {
            start_ms,
            title: title.into(),
        });
        previous = Some(start_ms);
    }
    Some(chapters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_multiline_chapter_list() {
        let notes = "Show notes\r\n\r\n(00:00) Introduction\r\n\r\n04:20 A listener’s story\r\n(01:02:30) Next steps";
        assert_eq!(
            parse(notes, 4_000_000),
            [
                Chapter {
                    start_ms: 0,
                    title: "Introduction".into()
                },
                Chapter {
                    start_ms: 260_000,
                    title: "A listener’s story".into()
                },
                Chapter {
                    start_ms: 3_750_000,
                    title: "Next steps".into()
                },
            ]
        );
    }

    #[test]
    fn preserves_literal_angle_brackets_in_plain_chapter_titles() {
        let notes = "0:00 Intro <3\n0:20 A > B\n0:40 Final story";
        let chapters = parse(notes, 60_000);
        let titles: Vec<_> = chapters
            .iter()
            .map(|chapter| chapter.title.as_str())
            .collect();
        assert_eq!(titles, ["Intro <3", "A > B", "Final story"]);
    }

    #[test]
    fn parses_html_nonbreaking_spaces_after_chapter_timestamps() {
        let notes = "<p>0:00&nbsp;Intro<br>00:20&#160;Second story<br>00:40&#xA0;Final story</p>";
        let chapters = parse_html(notes, 60_000);
        let offsets: Vec<_> = chapters.iter().map(|chapter| chapter.start_ms).collect();
        assert_eq!(offsets, [0, 20_000, 40_000]);
        assert_eq!(chapters[0].title, "Intro");
    }

    #[test]
    fn parses_html_blocks_and_entities() {
        let notes = "<p>Watch the discussion</p><ol><li>0:00 Intro</li><li>(00:35) Questions &amp; answers</li><li>00:59 Last topic</li></ol>";
        let chapters = parse_html(notes, 120_000);
        assert_eq!(chapters.len(), 3);
        assert_eq!(chapters[1].title, "Questions & answers");
        assert_eq!(chapters[2].start_ms, 59_000);
        assert_eq!(
            parse_html(
                "<p>0:00 Intro<BR />00:35 Questions &amp; answers<br>00:59 Last topic</p>",
                120_000
            ),
            chapters
        );
    }

    #[test]
    fn parses_labeled_inline_timestamps_from_episode_275() {
        let notes = concat!(
            "Sponsor link: https://example.com/showTIMESTAMPS:",
            "0:00:00 \"What The Sea Spat Back\"0:43:20 \"Have You Heard Of Sleeprunning?\"",
            "1:26:20 \"I Joined a Search and Rescue Team In The Ozarks.\" Learn more about your ad choices."
        );
        let chapters = parse(notes, 7_620_000);
        let offsets: Vec<_> = chapters.iter().map(|chapter| chapter.start_ms).collect();
        assert_eq!(offsets, [0, 2_600_000, 5_180_000]);
        assert_eq!(chapters[1].title, "Have You Heard Of Sleeprunning?");
        assert_eq!(
            chapters[2].title,
            "I Joined a Search and Rescue Team In The Ozarks."
        );
    }

    #[test]
    fn rejects_incomplete_and_invalid_chapters() {
        for notes in [
            "A sponsor mentions 0:00, 0:40, and 0:50.",
            "0:00 \"Intro\"0:40 \"Part two\"0:50 \"Part three\"",
            "0:00 Intro\n0:40 Part two",
            "0:10 Intro\n0:40 Part two\n0:50 Part three",
            "0:00 Intro\n0:40 Part two\n0:40 Duplicate",
            "0:00 Intro\n0:40 Part two\n0:35 Earlier",
            "0:00 Intro\n0:40 Part two\n0:60 Invalid",
            "0:00 Intro\n0:40 Part two\n1:00 At the end",
            "0:00 Intro\n0:40 Part two\n0:50",
            "0:00 Intro\n0:40 Part two\n999999:59:59 Overflow",
        ] {
            assert!(parse(notes, 60_000).is_empty(), "{notes}");
        }
        assert!(parse("0:00 Intro\n0:40 Part two\n0:50 Part three", 0).is_empty());
    }
}
