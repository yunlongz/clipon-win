import { describe, expect, it } from "vitest";
import {
  computeContrastRatios,
  formatBytes,
  formatRelativeTime,
  previewSnippetVariables,
  tokenizeCodeLine,
  transformTextContent,
} from "./formatters";

describe("clipon frontend formatters & utilities", () => {
  it("tokenizes code lines into keywords, properties, strings, numbers, and comments", () => {
    const jsTokens = tokenizeCodeLine('const limit = 100; // max items');
    expect(jsTokens.some((t) => t.type === "keyword" && t.value === "const")).toBe(true);
    expect(jsTokens.some((t) => t.type === "number" && t.value === "100")).toBe(true);
    expect(jsTokens.some((t) => t.type === "comment" && t.value.includes("max items"))).toBe(
      true
    );

    const jsonTokens = tokenizeCodeLine('  "encrypted": "AES-256-GCM"');
    expect(jsonTokens.some((t) => t.type === "property")).toBe(true);
    expect(jsonTokens.some((t) => t.type === "string" && t.value === '"AES-256-GCM"')).toBe(
      true
    );
  });

  it("formats relative timestamps in Chinese accurately", () => {
    const base = 1_700_000_000_000;
    expect(formatRelativeTime(base - 5_000, base)).toBe("刚刚");
    expect(formatRelativeTime(base - 42_000, base)).toBe("42 秒前");
    expect(formatRelativeTime(base - 180_000, base)).toBe("3 分钟前");
    expect(formatRelativeTime(base - 7_200_000, base)).toBe("2 小时前");
  });

  it("formats byte sizes cleanly", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatBytes(1024 * 1024 * 2.5)).toBe("2.50 MB");
  });

  it("computes WCAG contrast ratios against light and dark surfaces", () => {
    const ratios = computeContrastRatios(224, 112, 54);
    expect(ratios.onWhite).toMatch(/^\d+\.\d{2}:1$/);
    expect(ratios.onDark).toMatch(/^\d+\.\d{2}:1$/);
  });

  it("transforms JSON and plain text cleanly", () => {
    const ugly = '{"a":1,"b":[2,3]}';
    const pretty = transformTextContent(ugly, "pretty_json");
    expect(pretty).toContain('\n  "a": 1');
    expect(transformTextContent(pretty, "minify_json")).toBe(ugly);
    expect(transformTextContent("  hello \n\n  world  ", "trim_lines")).toBe("hello\nworld");
  });

  it("expands snippet dynamic placeholders", () => {
    const out = previewSnippetVariables("Date={{date}} Clip={{clipboard}}", "SampleText");
    expect(out).toMatch(/Date=\d{4}-\d{2}-\d{2} Clip=SampleText/);
  });
});
