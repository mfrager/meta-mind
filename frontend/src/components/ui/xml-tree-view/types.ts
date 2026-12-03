/**
 * Vendored UIPKGE `xml-tree-view` types (Phase 1 of the inspector split plan).
 *
 * Provenance: `uipkge.dev/r/react/xml-tree-view.json`
 * (mirror: `registry.directory/uday-a/uipkge-registry/xml-tree-view`,
 * repo `uday-a/uipkge-registry`). Vendored into the tree — not an npm dep —
 * per the design doc. Only shared dep is `lucide-react` (already present).
 *
 * Phase 1 keeps the stock uncontrolled behaviour (internal `expanded`
 * state). Phase 3 (§4 collapse-stability contract) lifts `expanded` above
 * `data` in the `rdf-xml-box.tsx` wrapper without forking these files.
 */

export type XmlNodeType = "element" | "text" | "comment" | "cdata";

export interface XmlAttr {
  name: string;
  value: string;
}

export interface XmlNode {
  type: XmlNodeType;
  /** Tag name for elements; empty for text / comment / cdata. */
  name: string;
  attributes: XmlAttr[];
  /** Character data for text / comment / cdata nodes. */
  text: string;
  children: XmlNode[];
}

export interface ParseXmlResult {
  root: XmlNode | null;
  error: string | null;
}

/**
 * Convert a DOM node into a lightweight tree for rendering.
 * Whitespace-only text nodes are dropped so the tree stays readable.
 */
function domToNode(node: Node): XmlNode | null {
  if (node.nodeType === Node.ELEMENT_NODE) {
    const el = node as Element;
    const attributes: XmlAttr[] = Array.from(el.attributes).map((a) => ({
      name: a.name,
      value: a.value,
    }));
    const children: XmlNode[] = [];
    el.childNodes.forEach((child) => {
      const converted = domToNode(child);
      if (converted) children.push(converted);
    });
    return { type: "element", name: el.tagName, attributes, text: "", children };
  }
  if (node.nodeType === Node.TEXT_NODE) {
    const text = node.textContent ?? "";
    if (!text.trim()) return null;
    return { type: "text", name: "", attributes: [], text, children: [] };
  }
  if (node.nodeType === Node.COMMENT_NODE) {
    return {
      type: "comment",
      name: "",
      attributes: [],
      text: node.textContent ?? "",
      children: [],
    };
  }
  if (node.nodeType === Node.CDATA_SECTION_NODE) {
    return {
      type: "cdata",
      name: "",
      attributes: [],
      text: node.textContent ?? "",
      children: [],
    };
  }
  return null;
}

/**
 * Returns a structured tree or a human-readable error.
 */
export function parseXml(source: string): ParseXmlResult {
  const trimmed = source?.trim() ?? "";
  if (!trimmed) return { root: null, error: "Empty XML" };

  if (typeof DOMParser === "undefined") {
    return { root: null, error: "DOMParser is not available in this environment" };
  }

  try {
    const doc = new DOMParser().parseFromString(trimmed, "application/xml");
    const parseError = doc.querySelector("parsererror");
    if (parseError) {
      const msg = parseError.textContent?.replace(/\s+/g, " ").trim() || "Invalid XML";
      return { root: null, error: msg };
    }
    const el = doc.documentElement;
    if (!el) return { root: null, error: "Empty document" };
    const root = domToNode(el);
    if (!root) return { root: null, error: "Could not read document element" };
    return { root, error: null };
  } catch (e) {
    return { root: null, error: e instanceof Error ? e.message : "Failed to parse XML" };
  }
}

/** Serialize a tree node (and descendants) back to XML. */
export function serializeXml(node: XmlNode, indent = 0): string {
  const pad = "  ".repeat(indent);

  if (node.type === "text") return node.text;
  if (node.type === "comment") return `${pad}<!--${node.text}-->`;
  if (node.type === "cdata") return `${pad}<![CDATA[${node.text}]]>`;

  const attrs =
    node.attributes.length > 0
      ? " " + node.attributes.map((a) => `${a.name}="${escapeAttr(a.value)}"`).join(" ")
      : "";

  if (node.children.length === 0) {
    return `${pad}<${node.name}${attrs} />`;
  }

  // Single text child → keep on one line
  if (node.children.length === 1 && node.children[0]!.type === "text") {
    return `${pad}<${node.name}${attrs}>${escapeText(node.children[0]!.text)}</${node.name}>`;
  }

  const inner = node.children.map((c) => serializeXml(c, indent + 1)).join("\n");
  return `${pad}<${node.name}${attrs}>\n${inner}\n${pad}</${node.name}>`;
}

function escapeAttr(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");
}

function escapeText(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;");
}

/** True when an element expands (has non-trivial children). */
export function isExpandable(node: XmlNode): boolean {
  if (node.type !== "element") return false;
  if (node.children.length === 0) return false;
  // Single text child stays inline — no expand
  if (node.children.length === 1 && node.children[0]!.type === "text") return false;
  return true;
}

/** Count element descendants (for summary). */
export function countElements(node: XmlNode): number {
  let n = node.type === "element" ? 1 : 0;
  for (const child of node.children) n += countElements(child);
  return n;
}

/** Stable expansion key for an element path. Never index-only: tag segments. */
export function pathKey(path: string[]): string {
  return path.join("/");
}

/** Walk every expandable element path in the tree. */
export function walkExpandable(
  node: XmlNode,
  path: string[],
  depth: number,
  maxDepth: number,
  visit: (path: string[]) => void,
): void {
  if (depth > maxDepth) return;
  if (isExpandable(node) && path.length > 0) visit(path);
  if (depth >= maxDepth) return;
  const siblings = new Map<string, number>();
  node.children.forEach((child) => {
    if (child.type !== "element") return;
    const ordinal = siblings.get(child.name) ?? 0;
    siblings.set(child.name, ordinal + 1);
    const segment = ordinal === 0 ? child.name : `${child.name}[${ordinal}]`;
    walkExpandable(child, [...path, segment], depth + 1, maxDepth, visit);
  });
}

/** True when the tree extends beyond `maxDepth` (rendering is clipped). */
export function isDepthClipped(node: XmlNode, maxDepth: number): boolean {
  let clipped = false;
  const visit = (current: XmlNode, depth: number): void => {
    if (clipped) return;
    if (depth >= maxDepth) {
      // Any element child below the cap means content is hidden.
      if (current.children.some((c) => c.type === "element")) clipped = true;
      return;
    }
    for (const child of current.children) {
      if (child.type === "element") visit(child, depth + 1);
    }
  };
  visit(node, 0);
  return clipped;
}

/** Child entries with stable per-sibling segments (`tag`, `tag[1]`, …). */
export function childEntries(node: XmlNode, path: string[]): Array<{ segment: string; path: string[]; child: XmlNode }> {
  const siblings = new Map<string, number>();
  const out: Array<{ segment: string; path: string[]; child: XmlNode }> = [];
  for (const child of node.children) {
    if (child.type !== "element" && child.type !== "comment" && child.type !== "cdata") {
      // Inline text children render inside the parent; they get no row.
      if (child.type === "text") continue;
    }
    const base = child.type === "element" ? child.name : child.type;
    const ordinal = siblings.get(base) ?? 0;
    siblings.set(base, ordinal + 1);
    const segment = ordinal === 0 ? base : `${base}[${ordinal}]`;
    out.push({ segment, path: [...path, segment], child });
  }
  return out;
}
