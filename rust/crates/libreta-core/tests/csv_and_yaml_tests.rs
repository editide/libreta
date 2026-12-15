mod common;

use common::repo_root;
use libreta_core::csv;
use libreta_core::schema::{FactTableFile, LineItem, decode_fact_table, parse_fact_table_opt};
use libreta_core::yaml;

#[test]
fn csv_splits_lines() {
    let cases: &[(&str, &[&str])] = &[
        ("a,b,c", &["a", "b", "c"]),
        ("a,,", &["a", "", ""]),
        ("a,\"Smith, Jones\",c", &["a", "Smith, Jones", "c"]),
        ("a,\"say \"\"hi\"\"\"", &["a", "say \"hi\""]),
        ("a,\"\"", &["a", ""]),
        ("a, \"x,y\" ,b", &["a", "x,y", "b"]),
        ("a,5\" screen", &["a", "5\" screen"]),
    ];
    for (line, expected) in cases {
        let actual = csv::try_split(line).expect(line);
        let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        assert_eq!(actual, exp, "line={line}");
    }
}

#[test]
fn csv_rejects_malformed_quotes() {
    assert!(csv::try_split("a,\"open").is_none());
    assert!(csv::try_split("a,\"closed\"trailing,b").is_none());
}

fn dump_fact_table(file: Option<&FactTableFile>) -> String {
    let Some(file) = file else {
        return "null".to_string();
    };
    let text = |t: Option<&str>| -> String {
        match t {
            None => "null".to_string(),
            Some(s) => format!("\"{}\"", s.replace('\n', "\\n")),
        }
    };
    let map_str = |m: Option<&indexmap::IndexMap<String, Option<String>>>| -> String {
        match m {
            None => "null".to_string(),
            Some(m) => {
                let parts: Vec<String> = m
                    .iter()
                    .map(|(k, v)| format!("{}: {}", text(Some(k)), text(v.as_deref())))
                    .collect();
                format!("{{{}}}", parts.join(", "))
            }
        }
    };
    let line_str = |line: Option<&LineItem>| -> String {
        match line {
            None => "null".to_string(),
            Some(l) => {
                let regions = match &l.image_regions {
                    None => "null".to_string(),
                    Some(r) => {
                        let parts: Vec<String> = r
                            .iter()
                            .map(|(k, v)| {
                                let rv = match v {
                                    None => "null".to_string(),
                                    Some(reg) => {
                                        format!(
                                            "[{} {} {} {}]",
                                            reg.x, reg.y, reg.width, reg.height
                                        )
                                    }
                                };
                                format!("{}: {rv}", text(Some(k)))
                            })
                            .collect();
                        format!("{{{}}}", parts.join(", "))
                    }
                };
                format!(
                    "{{{} {} {} {} {} {} {} {regions}}}",
                    text(Some(&l.label)),
                    text(l.units.as_deref()),
                    text(l.printed.as_deref()),
                    text(l.sign.as_deref()),
                    text(l.missing.as_deref()),
                    text(l.note.as_deref()),
                    map_str(l.cell_notes.as_ref()),
                )
            }
        }
    };

    let table = match &file.table {
        None => "null".to_string(),
        Some(t) => format!("{{{}}}", text(Some(&t.title))),
    };
    let source = match &file.source {
        None => "null".to_string(),
        Some(s) => format!(
            "{{{} {} {} {}}}",
            text(Some(&s.url)),
            text(Some(&s.image)),
            text(Some(&s.note)),
            map_str(s.details.as_ref())
        ),
    };
    let defaults = match &file.defaults {
        None => "null".to_string(),
        Some(d) => format!(
            "{{{} {} {} {}}}",
            text(Some(&d.units)),
            text(Some(&d.printed)),
            text(Some(&d.sign)),
            text(Some(&d.missing)),
        ),
    };
    let lines = match &file.line_items {
        None => "null".to_string(),
        Some(li) => {
            let parts: Vec<String> = li
                .iter()
                .map(|(k, v)| format!("{}: {}", text(Some(k)), line_str(v.as_ref())))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    };
    format!("table {table} source {source} defaults {defaults} line_items {lines}")
}

#[test]
fn fact_table_reader_matches_yamldotnet_cases() {
    let plain = "\
table:
  title: Net bookings
source:
  url: https://example.com/10-q.htm
  image: 2021-12-31.png
  note: \"Quoted: with a colon\"
  details:
    Document: sec-10-q.html
    Page: 12
defaults:
  units: millions
  printed: negated
  sign: contra
  missing: zero
line_items:
  net_bookings:
    label: Net Bookings
    units: ~
    note: |
      Two lines,
      kept apart.
    cell_notes:
      FY2021 Q3: 'It''s restated'
    image_regions:
      FY2021 Q3:
        x: 319
        y: 0
        width: 40
        height: -15
      '2024': {x: 1, y: 2, width: 3, height: 4}
  2024:
    label: 12
    printed: Null
    sign: null
    missing:
";

    let parsed = parse_fact_table_opt(plain, "plain.yaml").unwrap().unwrap();
    let reg_q3 = parsed.line_items.as_ref().unwrap()["net_bookings"]
        .as_ref()
        .unwrap()
        .image_regions
        .as_ref()
        .unwrap()["FY2021 Q3"]
        .unwrap();
    assert_eq!(
        (reg_q3.x, reg_q3.y, reg_q3.width, reg_q3.height),
        (319, 0, 40, -15)
    );
    let item_2024 = parsed.line_items.as_ref().unwrap()["2024"]
        .as_ref()
        .unwrap();
    assert_eq!(item_2024.label, "12");
    assert_eq!(item_2024.printed, None);
    assert_eq!(item_2024.sign, None);
    assert_eq!(item_2024.missing, None);

    // Empty / comment-only
    assert_eq!(
        dump_fact_table(parse_fact_table_opt("", "a.yaml").unwrap().as_ref()),
        "null"
    );
    assert_eq!(
        dump_fact_table(
            parse_fact_table_opt("# only a comment\n", "a.yaml")
                .unwrap()
                .as_ref()
        ),
        "null"
    );

    // Null sections & null entries
    assert!(
        parse_fact_table_opt("table:\n", "a.yaml")
            .unwrap()
            .unwrap()
            .table
            .is_none()
    );
    assert!(
        parse_fact_table_opt("table: ~\n", "a.yaml")
            .unwrap()
            .unwrap()
            .table
            .is_none()
    );
    assert!(parse_fact_table_opt("table:\n  title: x\n...\n", "a.yaml").is_ok());
    assert!(parse_fact_table_opt("%YAML 1.2\n---\ntable:\n  title: x\n", "a.yaml").is_ok());
    assert!(
        parse_fact_table_opt("line_items: ~\n", "a.yaml")
            .unwrap()
            .unwrap()
            .line_items
            .is_none()
    );
    assert!(
        parse_fact_table_opt("line_items:\n  a:\n", "a.yaml")
            .unwrap()
            .unwrap()
            .line_items
            .unwrap()["a"]
            .is_none()
    );
    assert!(
        parse_fact_table_opt("source:\n  details: ~\n", "a.yaml")
            .unwrap()
            .unwrap()
            .source
            .unwrap()
            .details
            .is_none()
    );

    // Details with null values
    let det = parse_fact_table_opt(
        "source:\n  details:\n    a: 1\n    b: ~\n    c:\n",
        "a.yaml",
    )
    .unwrap()
    .unwrap()
    .source
    .unwrap()
    .details
    .unwrap();
    assert_eq!(det["a"].as_deref(), Some("1"));
    assert_eq!(det["b"], None);
    assert_eq!(det["c"], None);

    // Duplicate keys: last wins, first order preserved
    let dup_li = parse_fact_table_opt(
        "line_items:\n  a: {label: x}\n  b: {label: z}\n  a: {label: y}\n",
        "a.yaml",
    )
    .unwrap()
    .unwrap()
    .line_items
    .unwrap();
    assert_eq!(dup_li.keys().cloned().collect::<Vec<_>>(), vec!["a", "b"]);
    assert_eq!(dup_li["a"].as_ref().unwrap().label, "y");

    // Quoted null literals stay strings, folded `>` stays string
    let quoted = parse_fact_table_opt(
        "line_items:\n  a:\n    label: \"~\"\n    note: ''\n    units: nUll\n",
        "a.yaml",
    )
    .unwrap()
    .unwrap();
    let qa = quoted.line_items.unwrap()["a"].clone().unwrap();
    assert_eq!(qa.label, "~");
    assert_eq!(qa.note.as_deref(), Some(""));
    assert_eq!(qa.units.as_deref(), Some("nUll"));

    let folded = parse_fact_table_opt("line_items:\n  a:\n    label: >\n      ~\n", "a.yaml")
        .unwrap()
        .unwrap();
    assert_eq!(
        folded.line_items.unwrap()["a"].as_ref().unwrap().label,
        "~\n"
    );

    // Tag + anchors/aliases
    let tagged = parse_fact_table_opt("line_items:\n  a:\n    label: !!str 12\n", "a.yaml")
        .unwrap()
        .unwrap();
    assert_eq!(
        tagged.line_items.unwrap()["a"].as_ref().unwrap().label,
        "12"
    );

    let aliased = parse_fact_table_opt("line_items:\n  a: &x {label: q}\n  b: *x\n", "a.yaml")
        .unwrap()
        .unwrap()
        .line_items
        .unwrap();
    assert_eq!(aliased["b"].as_ref().unwrap().label, "q");

    // YAML 1.1 integers (hex, +5, 1_000, octal 012, quoted trimmed, -0, i32::MAX)
    let ints1 = parse_fact_table_opt(
        "line_items:\n  a:\n    image_regions:\n      '2024': {x: 0x10, y: +5, width: 1_000, height: 012}\n",
        "a.yaml",
    )
    .unwrap()
    .unwrap();
    let r1 = ints1.line_items.unwrap()["a"]
        .as_ref()
        .unwrap()
        .image_regions
        .as_ref()
        .unwrap()["2024"]
        .unwrap();
    assert_eq!((r1.x, r1.y, r1.width, r1.height), (16, 5, 1000, 10));

    let ints2 = parse_fact_table_opt(
        "line_items:\n  a:\n    image_regions:\n      '2024': {x: '5', y: ' 6', width: \"7\", height: -0}\n",
        "a.yaml",
    )
    .unwrap()
    .unwrap();
    let r2 = ints2.line_items.unwrap()["a"]
        .as_ref()
        .unwrap()
        .image_regions
        .as_ref()
        .unwrap()["2024"]
        .unwrap();
    assert_eq!((r2.x, r2.y, r2.width, r2.height), (5, 6, 7, 0));

    // Error cases
    let must_fail = [
        "table:\n  title: x\n---\ntable:\n  title: y\n",
        "table: x\n",
        "table: [x]\n",
        "line_items: []\n",
        "line_items:\n  ~:\n    label: x\n",
        "line_items:\n  a:\n    label: [x]\n",
        "line_items:\n  a:\n    bogus: 1\n",
        "Line_items: {}\n",
        "line_items:\n  ? [a]\n  : {label: x}\n",
        "defaults: &d\n  units: m\ntable: *d\n",
        "<<: {table: {title: x}}\n",
        "source:\n  details:\n    a: [1, 2]\n",
        "source:\n  details:\n    a: {b: c}\n",
        "line_items:\n  a:\n    image_regions:\n      '2024': {x: , y: 1, width: 1, height: 1}\n",
        "line_items:\n  a:\n    image_regions:\n      '2024': {x: 1.0, y: 1, width: 1, height: 1}\n",
        "line_items:\n  a:\n    image_regions:\n      '2024': {x: 1e2, y: 1, width: 1, height: 1}\n",
        "line_items:\n  a:\n    image_regions:\n      '2024': {x: 999999999, y: 2147483647, width: 2147483648, height: 1}\n",
        "line_items:\n  a:\n    image_regions:\n      '2024': {x: 1, y: 1, width: 1, height: 1, depth: 1}\n",
        "line_items:\n  a:\n    label: \"unterminated\n",
        "line_items:\n  a:\n   label: x\n  label: y\n",
    ];
    for bad in must_fail {
        assert!(
            parse_fact_table_opt(bad, "bad.yaml").is_err(),
            "expected failure for:\n{bad}"
        );
    }
}

#[test]
fn reads_every_fact_table_in_sample_books() {
    let books = repo_root().join("books");
    let mut count = 0;
    fn walk(dir: &std::path::Path, count: &mut usize) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                walk(&p, count);
            } else if p.extension().and_then(|e| e.to_str()) == Some("csv")
                && p.components().any(|c| c.as_os_str() == "facts")
            {
                let yaml_path = p.with_extension("yaml");
                let text = std::fs::read_to_string(&yaml_path).unwrap();
                let res = libreta_core::schema::parse_yaml(
                    &text,
                    &yaml_path.to_string_lossy(),
                    decode_fact_table,
                );
                assert!(
                    res.is_ok(),
                    "failed {}: {:?}",
                    yaml_path.display(),
                    res.err()
                );
                *count += 1;
            }
        }
    }
    walk(&books, &mut count);
    assert!(count > 0);
}

#[test]
fn yaml_span_char_to_byte_handles_multibyte_utf8() {
    // Verify Marker::index() Unicode scalar -> UTF-8 byte offset lookup with non-ASCII text
    let src = "title: \"Café — €100\"\nline_items:\n  a:\n    label: 🚀\n";
    let docs = yaml::parse_documents(src, "utf8.yaml").unwrap();
    let entries = docs[0].as_mapping().unwrap();
    let title_val = &entries[0].value;
    let slice = &src[title_val.span.byte_start..title_val.span.byte_end];
    assert_eq!(slice, "\"Café — €100\"");
    assert_eq!(title_val.span.start_line, 1);
    assert_eq!(title_val.span.start_col, 8);
    let li = entries[1].value.as_mapping().unwrap()[0]
        .value
        .as_mapping()
        .unwrap()[0]
        .value
        .span;
    assert_eq!(&src[li.byte_start..li.byte_end], "🚀");
    assert_eq!(li.start_line, 4);
}
