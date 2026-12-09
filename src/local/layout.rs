const PARTS: &[&str] = &[
    "cd", "disc", "disk", "part", "track", "kapitel", "chapter", "teil",
];
const DISCS: &[&str] = &["cd", "disc", "disk", "teil"];
const EPISODES: &[&str] = &["folge", "episode", "ep"];

pub(super) struct Sequence<'a> {
    pub number: u32,
    pub suffix: Option<char>,
    pub title: &'a str,
}

impl Sequence<'_> {
    pub fn position(&self) -> String {
        if self.number == 0 {
            return String::new();
        }
        let mut position = self.number.to_string();
        position.extend(self.suffix);
        position
    }
}

pub(super) fn sequence(name: &str) -> Option<Sequence<'_>> {
    let name = name.trim();
    let (number, rest) = digits(name, 4).or_else(|| {
        let rest = after_word(name, EPISODES)?;
        digits(rest.trim_start_matches(separator), 4)
    })?;
    let suffix = rest.chars().next().filter(char::is_ascii_alphabetic);
    let rest = &rest[usize::from(suffix.is_some())..];
    if !rest.is_empty() && !rest.starts_with(separator) {
        return None;
    }
    let title = rest.trim_start_matches(separator);
    Some(Sequence {
        number,
        suffix: suffix.map(|c| c.to_ascii_lowercase()),
        title: if title.is_empty() { name } else { title },
    })
}

pub(super) fn multipart(stems: &[&str]) -> bool {
    if stems.iter().all(|name| part_token(name).is_some())
        || stems.iter().all(|name| disc_track(name).is_some())
    {
        return true;
    }
    let bases: Option<Vec<_>> = stems
        .iter()
        .map(|name| base_and_part(name).map(|(base, _)| normalized(base)))
        .collect();
    bases.is_some_and(|bases| {
        bases
            .first()
            .is_some_and(|first| !first.is_empty() && bases.iter().all(|base| base == first))
    })
}

pub(super) fn disc_number(name: &str) -> Option<u32> {
    number_after_word(name.trim(), DISCS)
}

pub(super) fn file_order(name: &str) -> (Option<u32>, Option<u32>) {
    if let Some((disc, track, _)) = disc_track(name) {
        return (Some(disc), Some(track));
    }
    (
        None,
        part_token(name)
            .or_else(|| base_and_part(name).map(|(_, part)| part))
            .or_else(|| sequence(name).map(|seq| seq.number)),
    )
}

pub(super) fn track_title(name: &str) -> &str {
    if let Some((_, _, text)) = disc_track(name).filter(|(_, _, text)| !text.is_empty()) {
        text
    } else if let Some(seq) = sequence(name) {
        seq.title
    } else {
        name.trim()
    }
}

pub(super) fn normalized(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn base_and_part(name: &str) -> Option<(&str, u32)> {
    let name = name.trim();
    if let Some(seq) = sequence(name)
        && seq.title != name
        && after_word(name, EPISODES).is_none()
    {
        return Some((seq.title, seq.number));
    }
    if let Some((base, tail)) = name
        .strip_suffix(')')
        .and_then(|text| text.rsplit_once('('))
        && let Some((number, "")) = digits(tail.trim(), 4)
    {
        return Some((base.trim_end(), number));
    }
    let tail_start = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (number, "") = digits(&name[tail_start..], 4)? else {
        return None;
    };
    let head = &name[..tail_start];
    if !head.ends_with(separator) {
        return None;
    }
    let head = head.trim_end_matches(separator);
    if EPISODES.iter().any(|word| head.eq_ignore_ascii_case(word)) {
        return None;
    }
    let base = head
        .rsplit_once(separator)
        .and_then(|(base, word)| {
            PARTS
                .iter()
                .any(|part| word.eq_ignore_ascii_case(part))
                .then_some(base.trim_end_matches(separator))
        })
        .unwrap_or(head);
    Some((base, number))
}

pub(super) fn part_token(name: &str) -> Option<u32> {
    match digits(name.trim(), 3) {
        Some((number, "")) => Some(number),
        _ => number_after_word(name.trim(), PARTS),
    }
}

fn number_after_word(name: &str, words: &[&str]) -> Option<u32> {
    let (number, "") = digits(after_word(name, words)?.trim_start_matches(separator), 9)? else {
        return None;
    };
    Some(number)
}

fn disc_track(name: &str) -> Option<(u32, u32, &str)> {
    let (disc, tail) = digits(name.trim(), 2)?;
    let tail = tail.strip_prefix(['-', '_', '.'])?;
    let (track, tail) = digits(tail.trim_start(), 3)?;
    (disc > 0 && (tail.is_empty() || tail.starts_with(separator)))
        .then(|| (disc, track, tail.trim_start_matches(separator)))
}

fn after_word<'a>(name: &'a str, words: &[&str]) -> Option<&'a str> {
    words.iter().find_map(|word| {
        name.get(..word.len())
            .filter(|prefix| prefix.eq_ignore_ascii_case(word))?;
        Some(&name[word.len()..])
    })
}

fn digits(value: &str, max: usize) -> Option<(u32, &str)> {
    let end = value.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=max).contains(&end) {
        return None;
    }
    Some((value[..end].parse().ok()?, &value[end..]))
}

fn separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '_' | '.' | '–' | '—' | ')' | ',')
}
