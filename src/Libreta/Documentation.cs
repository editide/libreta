using System.Reflection;

namespace Libreta;

/// <summary>The reference topics, packaged from docs/topics so the binary prints the docs it was built with.</summary>
public static class Documentation
{
  public static IReadOnlyList<(DocumentationTopic Topic, string Name)> Topics { get; } =
  [
    (DocumentationTopic.Facts, "facts"),
    (DocumentationTopic.Formulas, "formulas"),
    (DocumentationTopic.Views, "views"),
    (DocumentationTopic.Checks, "checks"),
    (DocumentationTopic.Formats, "formats"),
    (DocumentationTopic.Composition, "composition"),
    (DocumentationTopic.Sensitivities, "sensitivities"),
    (DocumentationTopic.Regions, "regions"),
    (DocumentationTopic.Cli, "cli"),
    (DocumentationTopic.Export, "export")
  ];

  public static string AvailableTopics => string.Join(", ", Topics.Select(topic => topic.Name));

  public static bool TryParseTopic(string name, out DocumentationTopic topic)
  {
    foreach ((DocumentationTopic candidate, string candidateName) in Topics)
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
    string name = topic == DocumentationTopic.Index
      ? "index"
      : Topics.FirstOrDefault(entry => entry.Topic == topic).Name
        ?? throw new ArgumentOutOfRangeException(nameof(topic), topic, null);
    Assembly assembly = typeof(Documentation).Assembly;
    using Stream stream = assembly.GetManifestResourceStream($"Libreta.Docs.{name}.md")
      ?? throw new InvalidOperationException($"Packaged documentation '{name}' is missing.");
    using var reader = new StreamReader(stream);
    writer.WriteLine(reader.ReadToEnd().TrimEnd());
  }


}