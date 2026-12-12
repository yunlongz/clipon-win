export interface CodeToken {
  type: "keyword" | "string" | "number" | "comment" | "property" | "plain";
  value: string;
}

const KEYWORDS = new Set([
  "function",
  "const",
  "let",
  "var",
  "return",
  "if",
  "else",
  "for",
  "while",
  "import",
  "from",
  "export",
  "default",
  "interface",
  "type",
  "class",
  "async",
  "await",
  "pub",
  "fn",
  "struct",
  "enum",
  "impl",
  "use",
  "mod",
  "match",
  "mut",
  "true",
  "false",
  "null",
  "None",
  "Some",
  "Ok",
  "Err",
  "def",
  "elif",
  "except",
  "try",
  "SELECT",
  "FROM",
  "WHERE",
  "INSERT",
  "INTO",
  "UPDATE",
  "SET",
  "DELETE",
  "CREATE",
  "TABLE",
  "ORDER",
  "BY",
  "LIMIT",
  "JOIN",
  "AND",
  "OR",
]);

const TOKEN_REGEX =
  /(\/\/[^\n]*|#[^\n]*|--[^\n]*)|("(?:\\.|[^"\\])*"(?:\s*:)?|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)|\b(\d+(?:\.\d+)?)\b|\b([A-Za-z_][A-Za-z0-9_]*)\b/g;

export function tokenizeCodeLine(line: string): CodeToken[] {
  const tokens: CodeToken[] = [];
  let lastIndex = 0;
  TOKEN_REGEX.lastIndex = 0;

  let match: RegExpExecArray | null;
  while ((match = TOKEN_REGEX.exec(line)) !== null) {
    if (match.index > lastIndex) {
      tokens.push({
        type: "plain",
        value: line.slice(lastIndex, match.index),
      });
    }
    const [full, comment, strLit, numLit, ident] = match;
    if (comment !== undefined) {
      tokens.push({ type: "comment", value: full });
    } else if (strLit !== undefined) {
      if (full.trimEnd().endsWith(":")) {
        tokens.push({ type: "property", value: full });
      } else {
        tokens.push({ type: "string", value: full });
      }
    } else if (numLit !== undefined) {
      tokens.push({ type: "number", value: full });
    } else if (ident !== undefined) {
      if (KEYWORDS.has(ident) || KEYWORDS.has(ident.toUpperCase())) {
        tokens.push({ type: "keyword", value: full });
      } else {
        tokens.push({ type: "plain", value: full });
      }
    }
    lastIndex = match.index + full.length;
  }

  if (lastIndex < line.length) {
    tokens.push({ type: "plain", value: line.slice(lastIndex) });
  }
  return tokens;
}

export function formatRelativeTime(tsMs: number, nowMs: number = Date.now()): string {
  const diffSec = Math.max(0, Math.floor((nowMs - tsMs) / 1000));
  if (diffSec < 15) return "刚刚";
  if (diffSec < 60) return `${diffSec} 秒前`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin} 分钟前`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr} 小时前`;
  const diffDay = Math.floor(diffHr / 24);
  if (diffDay === 1) return "昨天";
  if (diffDay < 7) return `${diffDay} 天前`;
  const d = new Date(tsMs);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mi = String(d.getMinutes()).padStart(2, "0");
  return `${mm}-${dd} ${hh}:${mi}`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function relativeLuminance(r: number, g: number, b: number): number {
  const toLinear = (c: number) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b);
}

export function computeContrastRatios(r: number, g: number, b: number): {
  onWhite: string;
  onDark: string;
} {
  const lum = relativeLuminance(r, g, b);
  const whiteLum = 1.0;
  const darkLum = relativeLuminance(17, 19, 23);
  const ratioWhite = (Math.max(lum, whiteLum) + 0.05) / (Math.min(lum, whiteLum) + 0.05);
  const ratioDark = (Math.max(lum, darkLum) + 0.05) / (Math.min(lum, darkLum) + 0.05);
  return {
    onWhite: `${ratioWhite.toFixed(2)}:1`,
    onDark: `${ratioDark.toFixed(2)}:1`,
  };
}

export type TextTransformAction =
  | "pretty_json"
  | "minify_json"
  | "trim_lines"
  | "upper"
  | "lower";

export function transformTextContent(text: string, action: TextTransformAction): string {
  switch (action) {
    case "pretty_json": {
      const parsed = JSON.parse(text);
      return JSON.stringify(parsed, null, 2);
    }
    case "minify_json": {
      const parsed = JSON.parse(text);
      return JSON.stringify(parsed);
    }
    case "trim_lines":
      return text
        .split(/\r?\n/)
        .map((l) => l.trim())
        .filter((l) => l.length > 0)
        .join("\n");
    case "upper":
      return text.toUpperCase();
    case "lower":
      return text.toLowerCase();
  }
}

export function previewSnippetVariables(
  template: string,
  sampleClipboard: string = "当前剪贴板文本"
): string {
  const now = new Date();
  const yyyy = now.getFullYear();
  const mm = String(now.getMonth() + 1).padStart(2, "0");
  const dd = String(now.getDate()).padStart(2, "0");
  const hh = String(now.getHours()).padStart(2, "0");
  const mi = String(now.getMinutes()).padStart(2, "0");
  const ss = String(now.getSeconds()).padStart(2, "0");
  const dateStr = `${yyyy}-${mm}-${dd}`;
  const timeStr = `${hh}:${mi}:${ss}`;

  return template
    .replaceAll("{{date}}", dateStr)
    .replaceAll("{{time}}", timeStr)
    .replaceAll("{{datetime}}", `${dateStr} ${timeStr}`)
    .replaceAll("{{clipboard}}", sampleClipboard)
    .replaceAll("{{uuid}}", "550e8400-e29b-41d4-a716-446655440000");
}
