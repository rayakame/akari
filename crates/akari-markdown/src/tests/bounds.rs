// D73, counted in steps so it holds on any machine.

use crate::{parse_inline_reply_with_steps, parse_notification_with_steps, parse_with_steps};

use crate::STEPS_PER_BYTE as K;

fn steps(source: &str) -> u64 {
    parse_with_steps(source).1
}

fn reply_steps(source: &str) -> u64 {
    parse_inline_reply_with_steps(source).1
}

fn notification_steps(source: &str) -> u64 {
    parse_notification_with_steps(source).1
}

pub(crate) fn assert_bounded(source: &str) {
    if let Some(problem) = over_bound(source, steps(source), "parse") {
        panic!("{problem}");
    }
}

fn over_bound(source: &str, steps: u64, mode: &str) -> Option<String> {
    let bound = K * (source.len() as u64 + 1);
    (steps > bound).then(|| {
        format!(
            "{mode}: {steps} steps for {} bytes (bound {bound}): {:?}",
            source.len(),
            source.chars().take(40).collect::<String>()
        )
    })
}

// About 4,000 bytes each at scale 1, made the same way at 2, so growth can be compared.
pub(crate) fn pathological_at(scale: usize) -> Vec<String> {
    let r = |s: &str, n: usize| s.repeat(n * scale);
    let increasing_runs: String = (1..=88)
        .map(|n| "`".repeat(n) + "a")
        .collect::<String>()
        .repeat(scale);
    vec![
        r("`", 4000),
        r("` ``", 1000),
        "``` ".to_owned() + &r("a", 4000),
        r("```", 1333),
        r("`a", 2000) + "``",
        r("``a", 1333),
        increasing_runs,
        r("*", 4000),
        r("_", 4000),
        r("~", 4000),
        r("|", 4000),
        r("*_", 2000),
        r("_*", 2000),
        r("**a", 1333),
        r("__a", 1333),
        r("||a", 1333),
        r("~~a", 1333),
        r("*a", 2000),
        r("_a", 2000),
        r("\\*", 1333),
        r("**\\", 1000),
        r("~~a~~_", 666),
        r("> a\n", 1000),
        r("> ", 2000),
        r("- a\n", 1000),
        r("- ", 2000),
        r("1. ", 1333),
        r(&("1. ".repeat(12) + "a\n"), 100),
        r("-# # ", 800),
        r(">>> ", 1000),
        r("# \n", 1333),
        r("- a\n  ", 571),
        r("<@1", 1333),
        r("<t:", 1333),
        "<t:".to_owned() + &r("1", 4000),
        r("<:a:", 1000),
        "<:".to_owned() + &r("a", 4000),
        r("</a:", 1000),
        "</".to_owned() + &r("a ", 2000),
        r("<id:", 1000),
        r("@", 4000),
        r("😀", 1000),
        r("😀\u{301}", 666),
        r("🇦", 1000),
        r("1\u{20e3}", 1000),
        r("\u{301}", 2000),
        r("👨\u{200d}", 571),
        r(":a", 2000),
        r(":", 4000),
        r(":a:", 1333),
        r("©", 2000),
        r("日本語", 444),
        r("[", 4000),
        r("]", 4000),
        r("[a](", 1000),
        r("[a](x \"", 571),
        r("[a](x '", 571),
        r("](", 2000),
        r("[a]", 1333),
        r("[", 1000) + &r("](https://a.co)", 200),
        r("[<@1>](https://a.co)", 200),
        r("[[<@1>]](https://a.co)", 181),
        "[a](https://a.co/".to_owned() + &r("(", 4000),
        "[a](https://a.co/".to_owned() + &r("(b", 2000) + ")",
        "[a](".to_owned() + &r("\\", 2000),
        r("<", 4000),
        r("<a", 2000),
        r("<a:/", 1000),
        "https://".to_owned() + &r("(", 2000) + &r(")", 2000),
        "https://a.co/".to_owned() + &r("x", 4000),
        r("http://", 571),
        r("<a@b.co", 571),
        r("<+1", 1333),
        r("* a\n", 804),
        r("1. a\n", 666),
        r("<a@b.c?", 571),
        "```ansi\n".to_owned() + &r("\x1b[1", 1000) + "\n```",
        "```ansi\n".to_owned() + &r("\x1b[1;", 1000) + "\n```",
        "```ansi\n".to_owned() + &r("\x1b[1m", 1000) + "\n```",
        "```ansi\n\x1b[".to_owned() + &r("1", 4000) + "\n```",
        r("```   ``` ", 400),
    ]
}

// Each level of a masked-link check chain or of italics parses the input again.
pub(crate) fn deep_contexts() -> Vec<(String, String)> {
    vec![
        (String::new(), String::new()),
        ("[".repeat(65) + "\n", "](http://a)".repeat(65)),
        ("*".repeat(66), "*".repeat(66)),
        ("||**__~~".to_owned(), "~~__**||".to_owned()),
        ("> ".to_owned(), String::new()),
    ]
}

fn assert_steps_grow_linearly(mode: &str, measure: fn(&str) -> u64) {
    let cases: Vec<(String, String)> = pathological_at(1)
        .into_iter()
        .zip(pathological_at(2))
        .collect();
    let contexts = deep_contexts();
    let pairs: Vec<_> = contexts
        .iter()
        .flat_map(|ctx| cases.iter().map(move |case| (ctx, case)))
        .collect();
    let workers = std::thread::available_parallelism()
        .map_or(4, |count| count.get().min(8))
        .max(1);
    let problems: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let pairs = &pairs;
                scope.spawn(move || {
                    let mut problems = Vec::new();
                    for ((before, after), (once, twice)) in
                        pairs.iter().skip(worker).step_by(workers)
                    {
                        let once = format!("{before}{once}{after}");
                        let twice = format!("{before}{twice}{after}");
                        let (a, b) = (measure(&once), measure(&twice));
                        problems.extend(over_bound(&once, a, mode));
                        problems.extend(over_bound(&twice, b, mode));
                        if b * 10 > a * 22 + 100 {
                            problems.push(format!(
                                "{mode}: {a} steps, then {b} for twice the input: {:?}",
                                once.chars().take(40).collect::<String>()
                            ));
                        }
                    }
                    problems
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    });
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn steps_grow_linearly_parse() {
    assert_steps_grow_linearly("parse", steps);
}

#[test]
fn steps_grow_linearly_reply() {
    assert_steps_grow_linearly("reply", reply_steps);
}

#[test]
fn steps_grow_linearly_notification() {
    assert_steps_grow_linearly("notification", notification_steps);
}

#[test]
#[ignore = "prints the steps per byte of each pathological input, to set K"]
fn step_ratios() {
    for input in deep_contexts().into_iter().flat_map(|(b, a)| {
        pathological_at(1)
            .into_iter()
            .map(move |p| format!("{b}{p}{a}"))
    }) {
        let ratio = steps(&input) as f64 / (input.len() + 1) as f64;
        println!(
            "{ratio:6.2} {:?}",
            input.chars().take(30).collect::<String>()
        );
    }
}

#[test]
fn asterisk_runs_nest_at_most_64_deep() {
    // 2n + 2 asterisks nest n italics around "**"; at 65 the innermost level stays text.
    let doc = crate::parse(&"*".repeat(132));
    let inline = &doc.blocks()[0].inlines[0];
    assert_eq!(
        inline.kind,
        crate::InlineKind::Text(crate::Span { start: 64, end: 68 })
    );
    assert_eq!(inline.style, crate::Style::ITALIC);
}

#[test]
fn line_rules_nest_at_most_64_deep() {
    // Subtext and headings alternate without limit; the 65th level stays text.
    let source = "-# # ".repeat(40) + "a";
    let doc = crate::parse(&source);
    assert_eq!(doc.blocks().len(), 1);
    let block = &doc.blocks()[0];
    assert_eq!(
        block.kind,
        crate::BlockKind::Heading(crate::HeadingLevel::One)
    );
    let crate::InlineKind::Text(shown) = block.inlines[0].kind else {
        panic!("text expected: {block:?}");
    };
    assert_eq!(&source[shown.range()], "-# # ".repeat(8) + "a");
}
