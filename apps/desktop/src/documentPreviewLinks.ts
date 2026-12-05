export type PreviewLink = { kind: "anchor" | "external"; href: string } | { kind: "inert" };

export function classifyPreviewLink(href: string | undefined): PreviewLink {
  if (!href || href !== href.trim()) return { kind: "inert" };
  if (href.startsWith("#")) return { kind: "anchor", href };
  if (/^https?:\/\//i.test(href)) {
    try {
      const url = new URL(href);
      if (url.hostname && (url.protocol === "http:" || url.protocol === "https:")) {
        return { kind: "external", href };
      }
    } catch { /* malformed external link stays inert */ }
  }
  return { kind: "inert" };
}
