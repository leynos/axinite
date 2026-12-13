/**
 * @file Lightweight markdown-to-HTML converter for chat responses.
 *
 * Covers the subset used by the mock backend and typical Axinite assistant
 * output: headings, bold/italic/code, lists, tables, and paragraphs.
 * This is intentionally minimal — a full markdown parser would be overkill
 * for the mockup.
 *
 * All input is HTML-escaped before markdown transforms are applied, so
 * untrusted content (user messages, tool output) cannot inject raw HTML. The
 * transforms then emit only a fixed set of attribute-free elements, which is
 * what makes assigning the output to `innerHTML` safe; keep both properties
 * (and `tests/markdown.test.ts`) intact if the subset grows.
 */

function escapeHtml(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

type BlockKind = "none" | "ul" | "ol" | "table";

function inlineMarkup(text: string): string {
  const codeSpans: string[] = [];
  const withPlaceholders = text.replaceAll(/`([^`]+)`/g, (_, content) => {
    const index = codeSpans.length;
    codeSpans.push(content);
    return `\uFFFDCODE${index}\uFFFD`;
  });
  const formatted = withPlaceholders
    .replaceAll(/\*\*(.+?)\*\*/g, "<strong>$1</strong>")
    .replaceAll(/\*(.+?)\*/g, "<em>$1</em>");
  return formatted.replaceAll(/\uFFFDCODE(\d+)\uFFFD/g, (match, indexStr) => {
    const span = codeSpans[Number(indexStr)];
    return span === undefined ? match : `<code>${span}</code>`;
  });
}

/**
 * Renders the supported Markdown subset to HTML after escaping source HTML.
 * The result contains only the formatter's generated tags and has no
 * attributes, making this the escape-first boundary for rendered chat text.
 */
export function renderMarkdown(source: string): string {
  const escaped = escapeHtml(source);
  const lines = escaped.split("\n");
  const html: string[] = [];
  let block: BlockKind = "none";
  let inCodeBlock = false;
  let paragraphBuffer: string[] = [];

  function closeBlock(): void {
    switch (block) {
      case "ul": {
        html.push("</ul>");
        break;
      }
      case "ol": {
        html.push("</ol>");
        break;
      }
      case "table": {
        html.push("</tbody></table>");
        break;
      }
    }
    block = "none";
  }

  function ensureList(kind: "ul" | "ol"): void {
    if (block === kind) return;
    closeBlock();
    html.push(kind === "ul" ? "<ul>" : "<ol>");
    block = kind;
  }

  function flushParagraph(): void {
    if (paragraphBuffer.length > 0) {
      html.push(`<p>${paragraphBuffer.join(" ")}</p>`);
      paragraphBuffer = [];
    }
  }

  function handleTableRow(line: string): boolean {
    if (!(line.startsWith("|") && line.endsWith("|"))) {
      if (block === "table") closeBlock();
      return false;
    }

    flushParagraph();
    const cells = line
      .slice(1, -1)
      .split("|")
      .map((c) => c.trim());

    if (cells.every((c) => /^[-:]+$/.test(c))) {
      return true;
    }

    if (block !== "table") {
      closeBlock();
      html.push(
        "<table>",
        `<thead><tr>${cells.map((c) => `<th>${inlineMarkup(c)}</th>`).join("")}</tr></thead>`,
        "<tbody>"
      );
      block = "table";
      return true;
    }

    html.push(
      `<tr>${cells.map((c) => `<td>${inlineMarkup(c)}</td>`).join("")}</tr>`
    );
    return true;
  }

  let fenceLength = 0;
  let fenceChar = "";
  let fenceIndent = 0;

  for (const raw of lines) {
    const line = raw.trimEnd();

    // Fenced code first: its contents are verbatim, so a line such as
    // `- delete` must not become a list item. CommonMark allows up to three
    // leading spaces and both backtick and tilde fences; the info string may
    // not repeat the fence character.
    const opening = line.match(/^( {0,3})(`{3,}|~{3,})(.*)$/);
    if (!inCodeBlock && opening) {
      const marker = opening[2] ?? "";
      const info = opening[3] ?? "";
      const markerChar = marker[0] ?? "";
      // Only a backtick fence forbids its own character in the info string.
      const infoInvalid = markerChar === "`" && info.includes("`");
      if (!infoInvalid) {
        flushParagraph();
        closeBlock();
        html.push("<pre><code>");
        inCodeBlock = true;
        fenceLength = marker.length;
        fenceChar = markerChar;
        fenceIndent = (opening[1] ?? "").length;
        continue;
      }
    }
    if (inCodeBlock) {
      const closing = line.match(/^ {0,3}(`{3,}|~{3,})[ \t]*$/);
      const closingMarker = closing?.[1] ?? "";
      if (
        closingMarker[0] === fenceChar &&
        closingMarker.length >= fenceLength
      ) {
        html.push("</code></pre>");
        inCodeBlock = false;
        fenceLength = 0;
        fenceChar = "";
        fenceIndent = 0;
        continue;
      }
      html.push(stripFenceIndent(line, fenceIndent));
      continue;
    }

    if (handleTableRow(line)) continue;

    // Heading
    const headingMatch = line.match(/^(#{1,6})\s+(.*)/);
    if (headingMatch) {
      flushParagraph();
      closeBlock();
      const [, hashes = "", title = ""] = headingMatch;
      const level = hashes.length;
      html.push(`<h${level}>${inlineMarkup(title)}</h${level}>`);
      continue;
    }

    // Unordered list
    if (/^[-*]\s+/.test(line)) {
      flushParagraph();
      ensureList("ul");
      html.push(`<li>${inlineMarkup(line.replace(/^[-*]\s+/, ""))}</li>`);
      continue;
    }

    // Ordered list
    const olMatch = line.match(/^\d+\.\s+(.*)/);
    if (olMatch) {
      flushParagraph();
      ensureList("ol");
      html.push(`<li>${inlineMarkup(olMatch[1] ?? "")}</li>`);
      continue;
    }

    closeBlock();

    // Empty line = paragraph break
    if (line.length === 0) {
      flushParagraph();
      continue;
    }

    // Regular text — accumulate into paragraph
    paragraphBuffer.push(inlineMarkup(line));
  }

  if (inCodeBlock) {
    html.push("</code></pre>");
  }
  flushParagraph();
  closeBlock();

  return html.join("\n");
}

/**
 * Remove up to `indent` leading indentation columns, preserving deeper
 * indentation.
 *
 * CommonMark measures block indentation in columns with four-column tab stops,
 * so a leading tab can be partially consumed: the consumed columns go, and the
 * unconsumed columns of that tab become spaces. Tabs after the first
 * non-whitespace character are internal and stay verbatim.
 */
function stripFenceIndent(line: string, indent: number): string {
  let column = 0;
  let index = 0;
  while (index < line.length && column < indent) {
    const char = line[index];
    if (char === " ") {
      column += 1;
      index += 1;
      continue;
    }
    if (char !== "\t") break;
    column += 4 - (column % 4);
    index += 1;
    if (column > indent) {
      return " ".repeat(column - indent) + line.slice(index);
    }
  }
  return line.slice(index);
}
