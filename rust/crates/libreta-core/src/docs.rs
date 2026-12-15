use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocumentationTopic {
    Index,
    Facts,
    Formulas,
    Views,
    Checks,
    Formats,
    Composition,
    Sensitivities,
    Regions,
    Cli,
    Export,
}

pub const TOPICS: &[(DocumentationTopic, &str)] = &[
    (DocumentationTopic::Facts, "facts"),
    (DocumentationTopic::Formulas, "formulas"),
    (DocumentationTopic::Views, "views"),
    (DocumentationTopic::Checks, "checks"),
    (DocumentationTopic::Formats, "formats"),
    (DocumentationTopic::Composition, "composition"),
    (DocumentationTopic::Sensitivities, "sensitivities"),
    (DocumentationTopic::Regions, "regions"),
    (DocumentationTopic::Cli, "cli"),
    (DocumentationTopic::Export, "export"),
];

pub fn available_topics() -> String {
    TOPICS
        .iter()
        .map(|(_, name)| *name)
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn try_parse_topic(name: &str) -> Option<DocumentationTopic> {
    TOPICS
        .iter()
        .find(|(_, candidate)| *candidate == name)
        .map(|(topic, _)| *topic)
}

pub fn content(topic: DocumentationTopic) -> &'static str {
    match topic {
        DocumentationTopic::Index => include_str!("../../../../docs/topics/index.md"),
        DocumentationTopic::Facts => include_str!("../../../../docs/topics/facts.md"),
        DocumentationTopic::Formulas => include_str!("../../../../docs/topics/formulas.md"),
        DocumentationTopic::Views => include_str!("../../../../docs/topics/views.md"),
        DocumentationTopic::Checks => include_str!("../../../../docs/topics/checks.md"),
        DocumentationTopic::Formats => include_str!("../../../../docs/topics/formats.md"),
        DocumentationTopic::Composition => include_str!("../../../../docs/topics/composition.md"),
        DocumentationTopic::Sensitivities => {
            include_str!("../../../../docs/topics/sensitivities.md")
        }
        DocumentationTopic::Regions => include_str!("../../../../docs/topics/regions.md"),
        DocumentationTopic::Cli => include_str!("../../../../docs/topics/cli.md"),
        DocumentationTopic::Export => include_str!("../../../../docs/topics/export.md"),
    }
}

pub fn write_topic<W: Write>(topic: DocumentationTopic, mut writer: W) -> std::io::Result<()> {
    writeln!(writer, "{}", content(topic).trim_end())
}
