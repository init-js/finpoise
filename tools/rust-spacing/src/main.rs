//! Add blank lines between Rust definitions without touching function bodies.
use std::{collections::BTreeSet, env, fs, process::ExitCode};
use syn::{spanned::Spanned, Item};

fn separate<T: Spanned>(items: &[T], grouped: impl Fn(&T, &T) -> bool, gaps: &mut BTreeSet<usize>) {
    for pair in items.windows(2) {
        let (left, right) = (&pair[0], &pair[1]);
        let start = right.span().start().line;
        if start == left.span().end().line + 1 && !grouped(left, right) {
            gaps.insert(start);
        }
    }
}

fn definitions(items: &[Item], gaps: &mut BTreeSet<usize>) {
    separate(
        items,
        |a, b| match (a, b) {
            (Item::Use(_), Item::Use(_)) => true,
            (Item::Mod(a), Item::Mod(b)) => a.content.is_none() && b.content.is_none(),
            _ => false,
        },
        gaps,
    );
    for item in items {
        match item {
            Item::Mod(module) => {
                if let Some((_, children)) = &module.content {
                    definitions(children, gaps);
                }
            }
            Item::Impl(block) => separate(&block.items, |_, _| false, gaps),
            Item::Trait(block) => separate(&block.items, |_, _| false, gaps),
            _ => {}
        }
    }
}

fn spaced(source: &str) -> syn::Result<String> {
    let mut gaps = BTreeSet::new();
    definitions(&syn::parse_file(source)?.items, &mut gaps);
    let mut output = String::new();
    for (i, line) in source.split_inclusive('\n').enumerate() {
        if gaps.contains(&(i + 1)) {
            output.push_str(if line.ends_with("\r\n") { "\r\n" } else { "\n" });
        }
        output.push_str(line);
    }
    Ok(output)
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let check = match args.next().as_deref() {
        Some("--check") => true,
        Some("--write") => false,
        _ => return Err("expected --check or --write followed by Rust files".into()),
    };
    let mut status = ExitCode::SUCCESS;
    for path in args {
        let source = fs::read_to_string(&path)?;
        let formatted = spaced(&source)?;
        if formatted != source {
            if check {
                eprintln!("{path} needs blank lines between definitions. Run make format.");
                status = ExitCode::FAILURE;
            } else {
                fs::write(path, formatted)?;
            }
        }
    }
    Ok(status)
}

#[test]
fn keeps_attributes_docs_imports_and_statements_together() {
    let input="use a;\nuse b;\npub(super) type Key = u32;\npub(super) fn generate() {}\n/// Docs\n#[cfg(test)]\nimpl A {\n    fn a() {\n        one();\n        two();\n    }\n    fn b() {}\n}\n";
    let expected = input
        .replace("b;\n", "b;\n\n")
        .replace("u32;\n", "u32;\n\n")
        .replace("{}\n///", "{}\n\n///")
        .replace("}\n    fn", "}\n\n    fn");
    assert_eq!(spaced(input).unwrap(), expected);
    assert_eq!(spaced(&expected).unwrap(), expected);
}
