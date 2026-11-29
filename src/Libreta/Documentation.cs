using System.Reflection;

namespace Libreta;

public static class Documentation
{
  public static IReadOnlyList<(DocumentationTopic Topic, string Name, string Summary)> Topics { get; } =
  [
    (DocumentationTopic.Facts, "facts", "CSV tables, sibling YAML metadata, missing values, and sign conventions."),
    (DocumentationTopic.Formulas, "formulas", "formulas.yaml expressions, references, dates, calculated columns, and overrides."),
    (DocumentationTopic.Views, "views", "view.yaml rows, columns, styles, comparisons, transpose, and navigation."),
    (DocumentationTopic.Checks, "checks", "checks.yaml reconciliation assertions and --check diagnostics."),
    (DocumentationTopic.Formats, "formats", "formats.yaml built-in units, number/date/text formatting, and inheritance."),
    (DocumentationTopic.Composition, "composition", "book.yaml layout, child book inclusions, :: references, and books:: wildcard."),
    (DocumentationTopic.Sensitivities, "sensitivities", "sensitivities.yaml 1D/2D tables and view integration."),
    (DocumentationTopic.Regions, "regions", "source.image, image_regions coordinates, --set-regions, and --show-regions."),
    (DocumentationTopic.Cli, "cli", "Book discovery, server options, headless queries, --at, and JSON payloads."),
    (DocumentationTopic.Export, "export", "Offline HTML snapshots and live-formula Excel workbooks.")
  ];

  public static string AvailableTopics => string.Join(", ", Topics.Select(topic => topic.Name));

  public static bool TryParseTopic(string name, out DocumentationTopic topic)
  {
    foreach ((DocumentationTopic candidate, string candidateName, _) in Topics)
    {
      if (string.Equals(candidateName, name, StringComparison.Ordinal))
      {
        topic = candidate;
        return true;
      }
    }
    topic = default;
    return false;
  }

  public static void Write(DocumentationTopic topic, TextWriter writer)
  {
    if (topic == DocumentationTopic.Index)
    {
      writer.WriteLine("# Libreta documentation");
      writer.WriteLine();
      writer.WriteLine("Run `libreta --docs <topic>` for a focused reference:");
      writer.WriteLine();
      int width = Topics.Max(entry => entry.Name.Length);
      foreach ((_, string entryName, string summary) in Topics)
      {
        writer.WriteLine($"  {entryName.PadRight(width)}  {summary}");
      }
      return;
    }

    string? name = Topics.FirstOrDefault(entry => entry.Topic == topic).Name;
    if (name is null)
    {
      throw new ArgumentOutOfRangeException(nameof(topic), topic, null);
    }
    Assembly assembly = typeof(Documentation).Assembly;
    using Stream stream = assembly.GetManifestResourceStream($"Libreta.Docs.{name}.md")
      ?? throw new InvalidOperationException($"Packaged documentation '{name}' is missing.");
    using var reader = new StreamReader(stream);
    writer.Write(reader.ReadToEnd());
  }


}