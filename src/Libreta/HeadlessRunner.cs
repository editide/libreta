using System.Text.Json;
using System.Text.RegularExpressions;

namespace Libreta;

public static class HeadlessRunner
{
  public static int Run(string root, CommandLineOptions options, InstanceRegistry registry,
    Func<string> interfaceFolder)
  {
    return options.Command switch
    {
      HeadlessCommand.Url => RunUrl(root, registry),
      HeadlessCommand.Export => RunExport(root, options.Output!, options.At, interfaceFolder),
      HeadlessCommand.SetRegions => RunSetRegions(root, options.RegionsTable!, options.RegionsFile!),
      HeadlessCommand.ShowRegions => RunShowRegions(root, options.RegionsTable!, options.Output!),
      HeadlessCommand command => Run(
        root, command, options.Query, options.Json, options.Lines, options.At, options.Names, options.Verbose,
        options.Views),
      _ => throw new ArgumentOutOfRangeException(nameof(options), options.Command, "not a headless command")
    };
  }

  /// <param name="at">The revision to read the book as, rather than the working tree.</param>
  public static int Run(string root, HeadlessCommand command, ViewQuery? query, bool json,
    IReadOnlyList<string>? lines = null, string? at = null, bool names = false, bool verbose = false,
    IReadOnlyList<string>? views = null)
  {
    using GitFiles? commit = at is null ? null : GitFiles.Open(root, at);
    Book book = Book.Load(root, commit);
    return command switch
    {
      HeadlessCommand.List => RunList(book, json),
      HeadlessCommand.Lines => RunLines(book, lines!, json, names),
      HeadlessCommand.Check => RunCheck(book, json, verbose),
      HeadlessCommand.View => RunViews(book, views ?? [query!.ViewId], json),
      HeadlessCommand.Value => RunValue(LoadView(book, query!.ViewId), query, json),
      _ => throw new ArgumentOutOfRangeException(nameof(command), command, "not a console command")
    };
  }

  private static int RunUrl(string root, InstanceRegistry registry)
  {
    ServerInstance? running = registry.Find(root);
    if (running is null)
    {
      Console.Error.WriteLine($"no server is running {root}.");
      return 1;
    }
    Console.WriteLine(running.Url);
    return 0;
  }

  private static int RunExport(string root, string output, string? at, Func<string> interfaceFolder)
  {
    using GitFiles? commit = at is null ? null : GitFiles.Open(root, at);
    if (Path.GetExtension(output).Equals(".xlsx", StringComparison.OrdinalIgnoreCase))
    {
      // Built in memory so a book that fails to export leaves no half-written workbook behind.
      using var workbook = new MemoryStream();
      XlsxExport.Write(root, workbook, commit);
      File.WriteAllBytes(output, workbook.ToArray());
    }
    else
    {
      File.WriteAllText(output, HtmlExport.Build(root, interfaceFolder(), source: commit));
    }
    Console.WriteLine($"  wrote {output} ({new FileInfo(output).Length / 1024} KB)");
    return 0;
  }

  private static int RunSetRegions(string root, string table, string file)
  {
    SourceRegionResult result = SourceRegionWriter.Write(root, table, file);
    Console.WriteLine($"  wrote {result.Regions} regions to {table}");
    if (result.Unboxed.Count > 0)
    {
      Console.WriteLine($"  unboxed: {SourceRegionWriter.Summarize(result.Unboxed)}");
    }
    return 0;
  }

  private static int RunShowRegions(string root, string table, string output)
  {
    List<RegionImage> images = SourceRegionImages.Write(root, table, output);
    int width = images.Select(image => image.Line.Length + image.Period.Length + 2).DefaultIfEmpty().Max();
    int printedWidth = images.Select(image => image.Printed.Length).DefaultIfEmpty().Max();
    foreach (RegionImage image in images)
    {
      string cell = $"{image.Line}[{image.Period}]";
      Console.WriteLine(
        $"  {cell.PadRight(width)}  {image.Printed.PadRight(printedWidth)}  {image.File ?? image.Problem}");
    }
    Console.WriteLine($"  {images.Count(image => image.File is not null)} regions written to {output}");
    return images.Any(image => image.Problem is not null) ? 1 : 0;
  }

  private static int RunList(Book book, bool json)
  {
    ViewCatalog catalog = CatalogLoader.Load(book, 1);
    if (json)
    {
      Console.WriteLine(JsonSerializer.Serialize(catalog.Views, PayloadJson.TerminalOptions));
      return 0;
    }
    foreach (ViewCatalogEntry entry in catalog.Views)
    {
      Console.WriteLine(entry.Id);
    }
    return 0;
  }

  /// <summary>Loads the book once for every line, so a caller reading many pays one start, and reads every line in the
  /// book when no name is given. Exits non-zero only when a name is unknown, a wildcard matches nothing, or a line
  /// fails to evaluate; a cell with no value is marked, not a failure.</summary>
  private static int RunLines(Book book, IReadOnlyList<string> requests, bool json, bool namesOnly)
  {
    List<(string Name, string? Error)> resolved = ResolveLineRequests(book, requests);
    if (namesOnly)
    {
      return RunLineNames(book, resolved, json);
    }
    var views = new Dictionary<string, (View View, Engine Engine)>();
    List<LinePayload> lines = resolved
      .Select(entry => entry.Error is not null
        ? new LinePayload { Name = entry.Name, Error = entry.Error }
        : ReadLine(book, views, entry.Name))
      .ToList();
    if (json)
    {
      Console.WriteLine(JsonSerializer.Serialize(lines, PayloadJson.TerminalOptions));
    }
    else
    {
      foreach (LinePayload line in lines)
      {
        if (line.Error is not null)
        {
          Console.WriteLine($"{line.Name}  error: {line.Error}");
          continue;
        }
        string values = string.Join(", ", PopulatedValues(line));
        Console.WriteLine(values.Length > 0 ? $"{line.Name}  {values}" : line.Name);
      }
    }
    return lines.Any(line => line.Error is not null) ? 1 : 0;
  }

  private static int RunLineNames(Book book, List<(string Name, string? Error)> resolved, bool json)
  {
    var names = new List<string>();
    bool failed = false;
    foreach ((string name, string? error) in resolved)
    {
      if (error is not null)
      {
        Console.Error.WriteLine(error);
        failed = true;
        continue;
      }
      string? canonical = book.Resolve(name, "");
      if (canonical is null)
      {
        Console.Error.WriteLine($"Unknown line '{name}'.");
        failed = true;
        continue;
      }
      names.Add(canonical);
    }
    if (json)
    {
      Console.WriteLine(JsonSerializer.Serialize(names, PayloadJson.TerminalOptions));
    }
    else
    {
      foreach (string name in names)
      {
        Console.WriteLine(name);
      }
    }
    return failed ? 1 : 0;
  }

  private static List<(string Name, string? Error)> ResolveLineRequests(Book book, IReadOnlyList<string> requests)
  {
    List<string> all = book.Facts.Keys.Concat(book.Formulas.Keys).Distinct().Order(StringComparer.Ordinal).ToList();
    if (requests.Count == 0)
    {
      return all.Select(name => (name, (string?)null)).ToList();
    }
    var resolved = new List<(string Name, string? Error)>();
    var seen = new HashSet<string>(StringComparer.Ordinal);
    foreach (string request in requests)
    {
      if (request.Contains('*'))
      {
        Regex pattern = WildcardRegex(request);
        List<string> matches = all.Where(name => pattern.IsMatch(name)).ToList();
        if (matches.Count == 0)
        {
          resolved.Add((request, $"No lines matching '{request}'."));
          continue;
        }
        foreach (string match in matches)
        {
          if (seen.Add(match))
          {
            resolved.Add((match, null));
          }
        }
      }
      else
      {
        // An unknown name stays as typed, so its error names what was asked.
        string name = book.Resolve(request, "") ?? request;
        if (seen.Add(name))
        {
          resolved.Add((name, null));
        }
      }
    }
    return resolved;
  }

  private static Regex WildcardRegex(string pattern)
  {
    string normalized = BookStructure.Normalize(pattern);
    return new Regex($"^{Regex.Escape(normalized).Replace("\\*", ".*")}$", RegexOptions.CultureInvariant);
  }

  private static IEnumerable<string> PopulatedValues(LinePayload line)
  {
    for (int index = 0; index < line.Columns!.Count; index++)
    {
      if (line.Unresolved?[index] == true || string.IsNullOrEmpty(line.Display![index]))
      {
        continue;
      }
      yield return $"{line.Columns[index]} {line.Display[index]}";
    }
  }

  private static LinePayload ReadLine(Book book, Dictionary<string, (View View, Engine Engine)> views, string name)
  {
    string? line = book.Resolve(name, "");
    if (line is null)
    {
      return new LinePayload { Name = name, Error = $"Unknown line '{name}'." };
    }
    try
    {
      book.Facts.TryGetValue(line, out Fact? fact);
      string scope = book.ScopeOf(line)!;
      // Each scope formats with the formats.yaml nearest its folder, as a view there would.
      if (!views.TryGetValue(scope, out (View View, Engine Engine) scoped))
      {
        View view = View.ForCheckScope(book, book.FoldersByScope[scope]);
        scoped = (view, new Engine(view));
        views[scope] = scoped;
      }
      List<string> periods = book.PeriodsFor(scope);
      // Calculated columns follow the periods, by the names a reference writes them with; in a column that applies
      // only to facts, a formula line evaluates its own formula, as a view shows it.
      List<(string Name, string Column)> calculated = book.ColumnFormulas.Values
        .Select(formula => formula.Key)
        .Distinct()
        .Where(key => !periods.Contains(key))
        .Select(key => (Name: key, Column: book.ResolveColumn(key, scope)))
        .Where(column => column.Column is not null)
        .Select(column => (column.Name, column.Column!))
        .ToList();
      List<string> columns = [.. periods, .. calculated.Select(column => column.Name)];
      List<ResolvedCell> cells = periods
        .Concat(calculated.Select(column => column.Column))
        .Select(column => scoped.Engine.Cell(new CellCoordinate(line, column)))
        .ToList();
      Formatter formatter = scoped.View.Formatter;
      return new LinePayload
      {
        Name = name,
        Label = scoped.View.LabelOf(line),
        Kind = fact is null ? "formula" : "fact",
        Units = scoped.Engine.Units(line) ?? formatter.DefaultUnits,
        Contra = fact?.Contra == true ? true : null,
        Columns = columns,
        Exact = cells
          .Select(cell => cell.Text ?? (cell.Value is null ? null : formatter.Exact(cell.Units, cell.Value.Value)))
          .ToList(),
        Display = cells.Select(cell => cell.Unresolved
          ? formatter.Unresolved
          : PayloadBuilder.Display(scoped.View, cell, false)).ToList(),
        Unresolved = cells.Any(cell => cell.Unresolved) ? cells.Select(cell => cell.Unresolved).ToList() : null
      };
    }
    catch (Exception exception) when (exception is InvalidDataException or InvalidOperationException)
    {
      return new LinePayload { Name = name, Error = exception.Message };
    }
  }

  /// <summary>Every check in one pass, exiting non-zero on a failure, view error or missing line so a script can gate
  /// on it.</summary>
  private static int RunCheck(Book book, bool json, bool verbose)
  {
    ViewCatalog catalog = CatalogLoader.Load(book, 1);
    var checkedViews = new List<CheckedView>();
    var checkedScopes = new HashSet<string>();
    foreach (ViewCatalogEntry entry in catalog.Views)
    {
      View view = book.Views[entry.Id];
      checkedScopes.Add(view.Scope);
      try
      {
        ResolvedTable table = ResolvedTable.Build(view);
        // A line that is neither fact nor formula renders as an easy-to-miss gap on the page; here it is a defect.
        List<string> missing = table.Coordinates()
          .Select(coordinate => coordinate.Line)
          .Distinct()
          .Where(line => !view.Facts.ContainsKey(line) && !view.Formulas.ContainsKey(line))
          .ToList();
        var engine = new Engine(view);
        foreach (CellCoordinate coordinate in table.Coordinates()
          .Where(coordinate => view.Facts.ContainsKey(coordinate.Line) || view.Formulas.ContainsKey(coordinate.Line)))
        {
          engine.ValidateCell(coordinate);
        }
        List<Check> checks = book.Checks.Where(check => check.Scope == view.Scope).ToList();
        List<CheckPayload> checkPayloads =
          ViewTablePayloadBuilder.WithoutExpressions(PayloadBuilder.BuildChecks(view, engine, checks));
        checkedViews.Add(new CheckedView(entry.Id, entry.Title, null, checkPayloads, missing));
      }
      catch (Exception exception)
      {
        checkedViews.Add(new CheckedView(
          entry.Id, entry.Title, exception.Message, new List<CheckPayload>(), new List<string>()));
      }
    }
    foreach (IGrouping<string, Check> orphaned in book.Checks
      .Where(check => !checkedScopes.Contains(check.Scope))
      .GroupBy(check => check.Scope))
    {
      string id = orphaned.Key.Replace('.', '/');
      try
      {
        View view = View.ForCheckScope(book, book.FoldersByScope[orphaned.Key]);
        List<CheckPayload> checks =
          ViewTablePayloadBuilder.WithoutExpressions(PayloadBuilder.BuildChecks(view, new Engine(view), orphaned));
        checkedViews.Add(new CheckedView(id, id, null, checks, new List<string>()));
      }
      catch (Exception exception)
      {
        checkedViews.Add(new CheckedView(
          id, id, exception.Message, new List<CheckPayload>(), new List<string>()));
      }
    }

    int passed = checkedViews.Sum(view => view.Checks.Count(check => check.Passed));
    int failed = checkedViews.Sum(view => view.Checks.Count(check => !check.Passed));
    int errors = checkedViews.Count(view => view.Error is not null);
    int missingLines = checkedViews.Sum(view => view.Missing.Count);
    // A formula pinned to one column repeats its value under every column of its scope that no cell override takes.
    List<string> repeated = book.Formulas.Values
      .Where(formula => !formula.Flat && Expr.Pinned(formula.Expression) &&
        book.PeriodsFor(formula.Scope).Count(column => !book.CellOverrides.ContainsKey((formula.Name, column))) > 1)
      .Select(formula => formula.Name)
      .Order(StringComparer.Ordinal)
      .ToList();
    // A fact its table's image shows without an outline sends a reviewer hunting, but the value itself is sound.
    List<UnboxedFact> unboxed = SourceRegionWriter.Unboxed(book);
    bool ok = failed == 0 && errors == 0 && missingLines == 0;

    if (json)
    {
      List<CheckedView> reportedViews = verbose
        ? checkedViews
        : checkedViews
          .Where(HasProblems)
          .Select(view => view with { Checks = view.Checks.Where(check => !check.Passed).ToList() })
          .ToList();
      Console.WriteLine(JsonSerializer.Serialize(
        new
        {
          Ok = ok,
          Passed = passed,
          Failed = failed,
          Errors = errors,
          MissingLines = missingLines,
          Views = reportedViews,
          Repeated = repeated,
          Unboxed = unboxed
        },
        PayloadJson.TerminalOptions));
      return ok ? 0 : 1;
    }

    List<CheckedView> printedViews = verbose ? checkedViews : checkedViews.Where(HasProblems).ToList();
    int width = printedViews.Count == 0 ? 0 : printedViews.Max(view => view.Id.Length);
    foreach (CheckedView view in printedViews)
    {
      Console.WriteLine($"{view.Id.PadRight(width)}  {Summarize(view)}");
      foreach (CheckPayload check in view.Checks.Where(check => !check.Passed))
      {
        Console.WriteLine($"    {check.Name}: {Deltas(check)}");
      }
      foreach (string line in view.Missing)
      {
        Console.WriteLine($"    missing line: {line}");
      }
    }
    foreach (string line in repeated)
    {
      Console.WriteLine($"repeated line: {line}, the same in every column; move it to a folder of one column");
    }
    foreach (IGrouping<string, UnboxedFact> table in unboxed.GroupBy(fact => fact.Table))
    {
      Console.WriteLine($"unboxed: {table.Key} {SourceRegionWriter.Summarize(table)}");
    }
    if (printedViews.Count > 0 || repeated.Count > 0 || unboxed.Count > 0)
    {
      Console.WriteLine();
    }
    Console.WriteLine($"{passed + failed} checks in {checkedViews.Count} views: {passed} passed, {failed} failed, " +
      $"{errors} {Plural(errors, "view")} in error, {missingLines} missing {Plural(missingLines, "line")}" +
      (repeated.Count == 0 ? "" : $", {repeated.Count} repeated {Plural(repeated.Count, "line")}") +
      (unboxed.Count == 0 ? "" : $", {unboxed.Count} unboxed {Plural(unboxed.Count, "fact")}"));
    return ok ? 0 : 1;
  }

  private static bool HasProblems(CheckedView view)
  {
    return view.Error is not null || view.Missing.Count > 0 || view.Checks.Any(check => !check.Passed);
  }

  private static string Plural(int count, string word)
  {
    return count == 1 ? word : $"{word}s";
  }

  private static string Summarize(CheckedView view)
  {
    if (view.Error is not null)
    {
      return $"error: {view.Error}";
    }
    int failed = view.Checks.Count(check => !check.Passed);
    string checks = view.Checks.Count == 0 ? "no checks"
      : failed == 0 ? $"{view.Checks.Count} passed"
      : $"{view.Checks.Count - failed} passed, {failed} failed";
    return view.Missing.Count == 0 ? checks : $"{checks}, {view.Missing.Count} missing";
  }

  private static string Deltas(CheckPayload check)
  {
    return check.Periods.Count == 0
      ? "no period carries its facts"
      : string.Join(", ", check.Periods.Zip(check.Deltas, (period, delta) => $"{period} {delta}"));
  }

  private static int RunViews(Book book, IReadOnlyList<string> viewIds, bool json)
  {
    ViewCatalog catalog = CatalogLoader.Load(book, 1);
    List<(string Id, View View, ViewPayload Payload)> built = viewIds
      .Select(id =>
      {
        View view = LoadView(book, catalog, id);
        return (id, view, PayloadBuilder.Build(view, new Engine(view), 1));
      })
      .ToList();
    if (json)
    {
      if (built.Count == 1)
      {
        ViewTablePayload table = ViewTablePayloadBuilder.Build(built[0].Id, built[0].Payload);
        Console.WriteLine(JsonSerializer.Serialize(table, PayloadJson.TerminalOptions));
      }
      else
      {
        List<ViewTablePayload> tables = built
          .Select(entry => ViewTablePayloadBuilder.Build(entry.Id, entry.Payload))
          .ToList();
        Console.WriteLine(JsonSerializer.Serialize(tables, PayloadJson.TerminalOptions));
      }
    }
    else
    {
      for (int index = 0; index < built.Count; index++)
      {
        if (index > 0)
        {
          Console.WriteLine();
          Console.WriteLine("---");
          Console.WriteLine();
        }
        WriteTable(built[index].View, built[index].Payload);
      }
    }
    return 0;
  }

  /// <summary>Addresses a cell by coordinate, so a line and column name the same value in any orientation.</summary>
  private static int RunValue(View view, ViewQuery query, bool json)
  {
    ResolvedTable table = ResolvedTable.Build(view);
    string line = view.Resolve(query.Line!)
      ?? throw new InvalidDataException($"Unknown line '{query.Line}' in view '{query.ViewId}'.");
    string column = view.Book.CoordinateColumn(query.Column!, view.Scope, line);
    (int Row, int Column)? position = null;
    for (int row = 0; row < table.Rows.Count && position is null; row++)
    {
      for (int candidate = 0; candidate < table.Columns.Count; candidate++)
      {
        CellCoordinate? coordinate = table.Coordinate(row, candidate);
        if (coordinate?.Line == line && coordinate?.Column == column)
        {
          position = (row, candidate);
          break;
        }
      }
    }
    if (position is null)
    {
      IEnumerable<string> columns = table.Coordinates()
        .Where(coordinate => coordinate.Line == line)
        .Select(coordinate => ShortColumn(coordinate.Column, view.Scope))
        .Distinct();
      throw new InvalidDataException($"'{query.Line}[{query.Column}]' is not presented by view '{query.ViewId}'. " +
        $"Columns for this line: {string.Join(", ", columns)}");
    }

    var engine = new Engine(view);
    CellPayload cell = PayloadBuilder.BuildCell(view, engine, table, position.Value.Row, position.Value.Column);
    bool unresolved = cell.Unresolved || cell.Exact is null;
    if (json)
    {
      // An unresolved cell still prints, since its inputs show which one is missing.
      ValuePayload payload = ValuePayloadBuilder.Build(view, engine, query.ViewId, cell);
      Console.WriteLine(JsonSerializer.Serialize(payload, PayloadJson.TerminalOptions));
      return unresolved ? 1 : 0;
    }
    if (unresolved)
    {
      throw new InvalidDataException($"Value '{query.Line}[{query.Column}]' is unresolved.");
    }
    Console.WriteLine(cell.Exact);
    return 0;
  }

  /// <summary>A column formula's name as a user types it: bare within its own view, scoped elsewhere.</summary>
  private static string ShortColumn(string column, string scope)
  {
    string prefix = $"{scope}.";
    return column.StartsWith(prefix, StringComparison.Ordinal) ? column[prefix.Length..] : column;
  }

  private static View LoadView(Book book, string id)
  {
    return LoadView(book, CatalogLoader.Load(book, 1), id);
  }

  private static View LoadView(Book book, ViewCatalog catalog, string id)
  {
    if (!catalog.Views.Any(entry => entry.Id == id))
    {
      List<string> suggestions = SuggestViews(catalog, id);
      string hint = suggestions.Count > 0
        ? $" Did you mean: {string.Join(", ", suggestions)}?"
        : "";
      throw new InvalidDataException($"Unknown view '{id}'.{hint} Run with --list to list all views.");
    }
    return book.Views[id];
  }

  private static List<string> SuggestViews(ViewCatalog catalog, string requested)
  {
    string normalized = requested.Replace('.', '/').Replace('_', '-');
    return catalog.Views
      .Select(entry => entry.Id)
      .Where(candidate =>
        candidate.Equals(normalized, StringComparison.OrdinalIgnoreCase) ||
        candidate.EndsWith($"/{normalized}", StringComparison.OrdinalIgnoreCase) ||
        candidate.Contains(normalized, StringComparison.OrdinalIgnoreCase) ||
        normalized.Contains(candidate, StringComparison.OrdinalIgnoreCase))
      .OrderByDescending(candidate => candidate.Equals(normalized, StringComparison.OrdinalIgnoreCase))
      .ThenByDescending(candidate => candidate.EndsWith($"/{normalized}", StringComparison.OrdinalIgnoreCase))
      .Take(5)
      .ToList();
  }

  private static void WriteTable(View view, ViewPayload payload)
  {
    List<RowPayload> rows = payload.Rows.Where(row => row.Kind != "spacer").ToList();
    string prefix = view.Scope.Length > 0 ? $"{view.Scope}." : "";
    bool shortenScope = prefix.Length > 0 && rows.Any(row => row.Name.StartsWith(prefix, StringComparison.Ordinal));

    Console.WriteLine(payload.Title);
    if (payload.Subtitle.Length > 0)
    {
      Console.WriteLine(payload.Subtitle);
    }
    if (shortenScope)
    {
      Console.WriteLine($"Scope: {view.Scope}");
    }
    Console.WriteLine();

    List<int> keptColumns = Enumerable.Range(0, payload.Columns.Count)
      .Where(index => rows.Any(row => index < row.Cells.Count && !string.IsNullOrEmpty(row.Cells[index].Display)))
      .ToList();
    if (keptColumns.Count == 0)
    {
      keptColumns = Enumerable.Range(0, payload.Columns.Count).ToList();
    }

    var header = new List<string> { "Row", "Label" };
    header.AddRange(keptColumns.Select(index => payload.Columns[index].Label));
    WriteMarkdownRow(header);
    WriteMarkdownRow(header.Select(_ => "---"));
    foreach (RowPayload row in rows)
    {
      string rowName = shortenScope && row.Name.StartsWith(prefix, StringComparison.Ordinal)
        ? row.Name[prefix.Length..]
        : row.Name;
      var values = new List<string> { rowName, row.Label };
      values.AddRange(keptColumns.Select(index => index < row.Cells.Count ? row.Cells[index].Display : ""));
      WriteMarkdownRow(values);
    }

    if (payload.Checks.Count == 0)
    {
      return;
    }
    int passed = payload.Checks.Count(check => check.Passed);
    Console.WriteLine();
    Console.WriteLine($"Checks: {passed} passed, {payload.Checks.Count - passed} failed");
    foreach (CheckPayload check in payload.Checks.Where(check => !check.Passed))
    {
      Console.WriteLine($"- {check.Name}: {Deltas(check)}");
    }
  }

  private static void WriteMarkdownRow(IEnumerable<string> values)
  {
    Console.WriteLine($"| {string.Join(" | ", values.Select(Escape))} |");
  }

  private static string Escape(string value)
  {
    return value.Replace("|", "\\|").Replace("\r", " ").Replace("\n", " ");
  }

  private record CheckedView(
    string Id, string Title, string? Error, List<CheckPayload> Checks, List<string> Missing);


}

public static class ViewTablePayloadBuilder
{
  public static ViewTablePayload Build(string id, ViewPayload payload)
  {
    List<ViewTableColumnPayload> columns = payload.Columns
      .Select(column => new ViewTableColumnPayload(column.Name, column.Label))
      .ToList();
    List<ViewTableRowPayload> rows = payload.Rows.Select(row => Row(row, columns)).ToList();
    return new ViewTablePayload(
      id,
      payload.Title,
      Present(payload.Subtitle),
      columns,
      rows,
      WithoutExpressions(payload.Checks),
      payload.Sensitivities);
  }

  /// <summary>Drops the formula graph the page draws a check with; the terminal prints only the result.</summary>
  public static List<CheckPayload> WithoutExpressions(IEnumerable<CheckPayload> checks)
  {
    return checks.Select(check => check with { Expression = null }).ToList();
  }

  private static ViewTableRowPayload Row(RowPayload row, List<ViewTableColumnPayload> columns)
  {
    bool hasCells = row.Cells.Count > 0;
    bool elsewhere = row.Cells.Where((cell, index) => cell.Line != row.Name || cell.Column != columns[index].Name)
      .Any();
    return new ViewTableRowPayload
    {
      Name = Present(row.Name),
      Label = Present(row.Label),
      Kind = row.Kind,
      Style = Present(row.Style),
      Indent = row.Indent == 0 ? null : row.Indent,
      Units = Present(row.Units),
      Exact = hasCells ? row.Cells.Select(cell => cell.Exact).ToList() : null,
      Display = hasCells ? row.Cells.Select(cell => cell.Display).ToList() : null,
      Unresolved = row.Cells.Any(cell => cell.Unresolved)
        ? row.Cells.Select(cell => cell.Unresolved).ToList()
        : null,
      Contra = row.Cells.Any(cell => cell.Contra) ? row.Cells.Select(cell => cell.Contra).ToList() : null,
      Cells = elsewhere ? row.Cells.Select(cell => new ViewTableCellPayload(cell.Line, cell.Column)).ToList() : null
    };
  }

  private static string? Present(string value)
  {
    return value.Length == 0 ? null : value;
  }


}

/// <summary>A cell for someone reading JSON rather than the page: the calculation as one string, and the cells it
/// reads and is read by without the page's rendering detail.</summary>
public static class ValuePayloadBuilder
{
  public static ValuePayload Build(View view, Engine engine, string viewId, CellPayload cell)
  {
    string columnLabel = view.ColumnLabel(cell.Column);
    return new ValuePayload
    {
      View = viewId,
      Line = cell.Line,
      Column = cell.Column,
      Label = view.LabelOf(cell.Line),
      ColumnLabel = columnLabel == cell.Column ? null : columnLabel,
      Kind = cell.Kind,
      Units = cell.Units.Length == 0 ? null : cell.Units,
      Value = cell.Exact,
      Display = cell.Display,
      Unresolved = cell.Unresolved ? true : null,
      Contra = cell.Contra ? true : null,
      Formula = cell.Formula?.Text,
      Calculation = cell.Calculation is null ? null : Text(cell.Calculation),
      Inputs = cell.Calculation is null ? null : Inputs(engine, cell.Calculation),
      Note = cell.Note,
      Source = cell.Source is null
        ? null
        : new ValueSourcePayload(
          cell.Source.Table, cell.Source.Url, cell.Source.Image, cell.Source.Details, cell.Source.Note),
      Dependents = cell.Dependents.Count == 0
        ? null
        : cell.Dependents
          .Select(dependent => new ValueCellPayload
          {
            Line = dependent.Line,
            Column = dependent.Column,
            Label = dependent.Label,
            Display = dependent.Value,
            View = dependent.SourceView
          })
          .ToList()
    };
  }

  // The page's blank for an unresolved input vanishes in a single string.
  private static string Text(CalculationPayload calculation)
  {
    return string.Concat(calculation.Tokens.Select(token =>
      token.Dependency is not null && token.Text.Length == 0 ? "?" : token.Text));
  }

  private static List<ValueCellPayload>? Inputs(Engine engine, CalculationPayload calculation)
  {
    List<ValueCellPayload> inputs = calculation.Tokens
      .Where(token => token.Dependency is not null)
      .DistinctBy(token => (token.Dependency, token.Column))
      .Select(token => new ValueCellPayload
      {
        Line = token.Dependency!,
        Column = token.Column,
        Label = token.Label,
        Display = token.Missing is null ? token.Text : null,
        View = token.SourceView,
        Missing = token.Missing,
        Formula = token.Expansion is null ? null : engine.Cell(token.Dependency!, token.Column!).Formula,
        Calculation = token.Expansion is null ? null : Text(token.Expansion),
        Inputs = token.Expansion is null ? null : Inputs(engine, token.Expansion)
      })
      .ToList();
    return inputs.Count == 0 ? null : inputs;
  }


}
