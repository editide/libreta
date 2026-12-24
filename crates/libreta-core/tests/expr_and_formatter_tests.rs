mod common;

use common::TempFolder;
use libreta_core::expr::{self, Expr};
use libreta_core::formatter::Formatter;

#[test]
fn expression_parser_builds_the_expected_precedence_and_ast() {
    let e1 = expr::parse("2 ^ 3 ^ 2").unwrap();
    match e1 {
        Expr::Binary {
            op: '^',
            left,
            right,
        } => {
            assert!(matches!(*left, Expr::Number(_)));
            assert!(matches!(*right, Expr::Binary { op: '^', .. }));
        }
        other => panic!("unexpected: {other:?}"),
    }

    let e2 = expr::parse("-2 ^ 2").unwrap();
    match e2 {
        Expr::Unary { op: '-', operand } => {
            assert!(matches!(*operand, Expr::Binary { op: '^', .. }));
        }
        other => panic!("unexpected: {other:?}"),
    }

    let e3 = expr::parse("revenue[\"FY 2025\"]").unwrap();
    match e3 {
        Expr::Ref { name, column, .. } => {
            assert_eq!(name, "revenue");
            assert_eq!(column.as_deref(), Some("FY 2025"));
        }
        other => panic!("unexpected: {other:?}"),
    }

    let e4 = expr::parse("present_value[\"2026E\":\"2030E\"]").unwrap();
    match e4 {
        Expr::Range {
            name,
            start_column,
            end_column,
            ..
        } => {
            assert_eq!(name, "present_value");
            assert_eq!(start_column, "2026E");
            assert_eq!(end_column, "2030E");
        }
        other => panic!("unexpected: {other:?}"),
    }

    let e5 = expr::parse("if(ebit >= 0, max(ebit, 0), min(ebit, 0))").unwrap();
    match e5 {
        Expr::Function { name, arguments } => {
            assert_eq!(name, "if");
            assert_eq!(arguments.len(), 3);
            assert!(matches!(&arguments[0], Expr::Comparison { op, .. } if op == ">="));
            assert!(matches!(&arguments[1], Expr::Function { name, .. } if name == "max"));
            assert!(matches!(&arguments[2], Expr::Function { name, .. } if name == "min"));
        }
        other => panic!("unexpected: {other:?}"),
    }

    for func in ["average", "median"] {
        let s = format!("{func}(revenue[\"2023\":\"2025\"], 90)");
        let e = expr::parse(&s).unwrap();
        match e {
            Expr::Function { name, arguments } => {
                assert_eq!(name, func);
                assert_eq!(arguments.len(), 2);
                assert!(matches!(arguments[0], Expr::Range { .. }));
                assert!(matches!(arguments[1], Expr::Number(_)));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    assert!(matches!(expr::parse("1.5").unwrap(), Expr::Number(v) if v == 1.5));

    // UTF-16 ExprSpan check with surrogate-pair emoji in preceding quoted column
    let s_utf16 = "a[\"🚀\"] + b[\"2025\"]";
    let e_u16 = expr::parse(s_utf16).unwrap();
    if let Expr::Binary { left, right, .. } = e_u16 {
        if let Expr::Ref { start, length, .. } = *left {
            // a["🚀"] -> 'a'(1) '['(1) '"'(1) '🚀'(2 UTF-16) '"'(1) ']'(1) = 7 UTF-16 code units
            assert_eq!((start, length), (0, 7));
        }
        if let Expr::Ref { start, length, .. } = *right {
            // " + " is 3, so start = 10, b["2025"] length = 9
            assert_eq!((start, length), (10, 9));
        }
    }
}

fn load_formatter(folder: &TempFolder, book: &str) -> Formatter {
    let view = folder.path_to(&format!("{book}/view"));
    std::fs::create_dir_all(&view).unwrap();
    let files = Formatter::load_disk(&view, &folder.path_to(book)).unwrap();
    Formatter::new(files)
}

#[test]
fn formatter_inherits_and_overrides() {
    let folder = TempFolder::new();
    std::fs::create_dir_all(folder.path_to(".git")).unwrap();
    folder.write(
        "formats.yaml",
        "defaults:\n  units: percent\n  unresolved: \"?\"\n  dash: \"\"\nformats:\n  millions:\n    decimals: 0\n  percent:\n    scale: 100\n    decimals: 1\n    suffix: \"%\"\n",
    );
    folder.write(
        "book/formats.yaml",
        "formats:\n  millions:\n    decimals: 1\n",
    );

    let f = load_formatter(&folder, "book");
    assert_eq!(f.default_units(), Some("percent"));
    assert_eq!(f.unresolved(), "?");
    assert_eq!(f.dash(), "");
    assert_eq!(f.format(None, 0.125).unwrap(), "12.5%");
    assert_eq!(f.format(Some("millions"), -1234.0).unwrap(), "(1,234.0)");
    assert_eq!(f.format(Some("percent"), 0.125).unwrap(), "12.5%");
}

#[test]
fn formatter_inherits_defaults_and_named_formats_take_precedence() {
    let folder = TempFolder::new();
    std::fs::create_dir_all(folder.path_to(".git")).unwrap();
    folder.write(
        "formats.yaml",
        "defaults:\n  decimals: 1\n  separator: false\n  negative: minus\nformats:\n  millions:\n    separator: true\n  percent:\n    scale: 100\n    suffix: \"%\"\n",
    );
    folder.write(
        "book/formats.yaml",
        "defaults:\n  decimals: 2\n  separator: false\nformats:\n  millions:\n    decimals: 0\n",
    );

    let f = load_formatter(&folder, "book");
    assert_eq!(f.format(Some("millions"), -1234.0).unwrap(), "-1,234");
    assert_eq!(f.format(Some("percent"), -0.125).unwrap(), "-12.50%");
}

#[test]
fn formatter_stops_at_nearest_format_ancestor_without_git_root() {
    let folder = TempFolder::new();
    folder.write("formats.yaml", "formats:\n  percent:\n    decimals: 1\n");
    folder.write(
        "project/formats.yaml",
        "defaults:\n  decimals: 2\nformats:\n  percent:\n    scale: 100\n    suffix: \"%\"\n",
    );

    let f = load_formatter(&folder, "project/book");
    assert_eq!(f.format(Some("percent"), 0.125).unwrap(), "12.50%");
}

#[test]
fn formatter_built_in_defaults_and_layering() {
    let folder = TempFolder::new();
    let f = load_formatter(&folder, "book");
    assert_eq!(f.format(None, -1234.4).unwrap(), "(1,234)");
    assert_eq!(f.format(Some("percent"), 0.125).unwrap(), "12.5%");
    assert_eq!(f.format(Some("dollars"), -1234.4).unwrap(), "($1,234.40)");
    assert!(f.format(Some("millions"), 1.0).is_err());

    let f2_folder = TempFolder::new();
    f2_folder.write(
        "book/formats.yaml",
        "defaults:\n  decimals: 1\n  negative: minus\n",
    );
    let f2 = load_formatter(&f2_folder, "book");
    assert_eq!(f2.format(None, -1234.44).unwrap(), "-1,234.4");
    assert_eq!(f2.is_date(None), Some(false));

    let f3_folder = TempFolder::new();
    f3_folder.write(
        "book/formats.yaml",
        "formats:\n  percent:\n    scale: 100\n    decimals: 2\n",
    );
    let f3 = load_formatter(&f3_folder, "book");
    assert_eq!(f3.format(Some("percent"), 0.125).unwrap(), "12.50");
}

#[test]
fn formatter_dates_exact_and_is_rounded() {
    let folder = TempFolder::new();
    std::fs::create_dir_all(folder.path_to(".git")).unwrap();
    folder.write(
        "formats.yaml",
        "formats:\n  millions:\n    decimals: 1\n  date:\n    date: MMM d, yyyy\n",
    );
    let f = load_formatter(&folder, "book");
    assert_eq!(f.format(Some("date"), 46203.0).unwrap(), "Jun 30, 2026");
    assert_eq!(f.exact_for(Some("date"), 46203.0).unwrap(), "2026-06-30");
    assert_eq!(f.exact_for(Some("millions"), 1.25).unwrap(), "1.25");

    // Exact thresholds matching .NET 10 .ToString("R")
    assert_eq!(Formatter::exact(0.0), "0");
    assert_eq!(Formatter::exact(-0.0), "-0");
    assert_eq!(Formatter::exact(0.0001), "0.0001");
    assert_eq!(Formatter::exact(0.0000001), "1E-07");
    assert_eq!(Formatter::exact(1e-5), "1E-05");
    assert_eq!(Formatter::exact(1e16), "10000000000000000");
    assert_eq!(Formatter::exact(9e16), "90000000000000000");
    assert_eq!(Formatter::exact(1e17), "1E+17");

    // Sign check before rounding: -0.001 with decimals: 0 -> (0), -0.0 -> 0
    let rf = TempFolder::new();
    rf.write(
        "book/formats.yaml",
        "formats:\n  basis_points:\n    scale: 10000\n    decimals: 0\n    prefix: \"~\"\n    suffix: \" bp\"\n  percent:\n    scale: 100\n    decimals: 1\n    suffix: \"%\"\n  iso_date:\n    date: yyyy-MM-dd\n  short_date:\n    date: MMM d, yyyy\n  note:\n    text: true\n  whole:\n    decimals: 0\n",
    );
    let f4 = load_formatter(&rf, "book");
    assert_eq!(f4.format(Some("whole"), -0.001).unwrap(), "(0)");
    assert_eq!(f4.format(Some("whole"), -0.0).unwrap(), "0");
    assert!(!f4.is_rounded(Some("basis_points"), -0.0125).unwrap());
    assert!(f4.is_rounded(Some("basis_points"), 0.01251).unwrap());
    assert!(!f4.is_rounded(Some("percent"), 0.14).unwrap());
    assert!(f4.is_rounded(Some("percent"), 0.1415).unwrap());
    assert!(!f4.is_rounded(Some("percent"), 0.0).unwrap());
    assert!(!f4.is_rounded(Some("iso_date"), 46203.0).unwrap());
    assert!(f4.is_rounded(Some("short_date"), 46203.0).unwrap());
    assert!(!f4.is_rounded(Some("note"), 0.0).unwrap());
    // .NET (decimal)double converts at 15 significant digits
    assert!(!f4.is_rounded(Some("percent"), 0.1070000000000001).unwrap());
}

#[test]
fn formatter_custom_thousands_and_decimal_separators() {
    let folder = TempFolder::new();
    folder.write(
        "book/formats.yaml",
        "defaults:\n  separator: \".\"\n  decimal: \",\"\nformats:\n  euros:\n    decimals: 2\n    suffix: \" €\"\n  count:\n    decimals: 0\n  year:\n    decimals: 0\n    separator: false\n  french:\n    decimals: 1\n    separator: \" \"\n  empty_sep:\n    decimals: 0\n    separator: \"\"\n",
    );
    let f = load_formatter(&folder, "book");
    assert_eq!(
        f.format(Some("euros"), 1234567.89).unwrap(),
        "1.234.567,89 €"
    );
    assert_eq!(f.format(Some("euros"), -1234.5).unwrap(), "(1.234,50 €)");
    assert_eq!(f.format(Some("count"), 20500.0).unwrap(), "20.500");
    assert_eq!(f.format(Some("percent"), 0.125).unwrap(), "12,5%");
    assert_eq!(f.format(Some("year"), 2026.0).unwrap(), "2026");
    assert_eq!(f.format(Some("french"), 12345.6).unwrap(), "12 345,6");
    assert_eq!(f.format(Some("empty_sep"), 20000.0).unwrap(), "20000");
}
