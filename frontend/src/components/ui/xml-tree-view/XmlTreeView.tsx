'use client';

import * as React from "react";
import { AlertCircle, CodeXml, FoldVertical, Search, UnfoldVertical } from "lucide-react";

import { cn } from "@/lib/utils.ts";
import { MemoXmlTreeNode } from "./XmlTreeNode.tsx";
import {
  countElements,
  isDepthClipped,
  parseXml,
  pathKey,
  walkExpandable,
  type XmlNode,
} from "./types.ts";

export type { XmlNode } from "./types.ts";

export interface XmlTreeViewProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "data" | "onCopy"> {
  /** Raw XML string to parse and display. */
  data: string;
  expandDepth?: number;
  maxDepth?: number;
  showSearch?: boolean;
  showToolbar?: boolean;
  /** Override path root label; defaults to the document element name. */
  rootLabel?: string;
  onCopy?: (value: string, path: string) => void;
  /**
   * Controlled expansion keys (§4 collapse-stability contract). When provided,
   * the viewer never resets expansion on `data` changes or search: search
   * expands through an ephemeral overlay and clearing restores this set.
   * Omit for the stock uncontrolled behaviour (internal state + defaults).
   */
  expanded?: Set<string>;
  /** Notifies the owner of user-driven expansion changes (controlled mode). */
  onExpandedChange?: (next: Set<string>) => void;
}

const tagColor = "text-violet-600 dark:text-violet-400";
const attrNameColor = "text-blue-600 dark:text-blue-400";
const attrValueColor = "text-emerald-600 dark:text-emerald-400";
const textColor = "text-emerald-600 dark:text-emerald-400";
const commentColor = "text-muted-foreground";
const punctColor = "text-muted-foreground";

const XmlTreeView = React.forwardRef<HTMLDivElement, XmlTreeViewProps>(function XmlTreeView(props, ref) {
  const {
    data,
    expandDepth = 1,
    maxDepth = 100,
    showSearch = true,
    showToolbar = true,
    rootLabel,
    onCopy,
    expanded: controlledExpanded,
    onExpandedChange,
    className,
    ...rest
  } = props;

  const isControlled = controlledExpanded !== undefined;

  const [internalExpanded, setInternalExpanded] = React.useState<Set<string>>(() => new Set());
  const [search, setSearch] = React.useState("");
  const [searchOverlay, setSearchOverlay] = React.useState<Set<string> | null>(null);
  const [copiedPath, setCopiedPath] = React.useState<string | null>(null);

  // Memoized parse: identical `data` never re-parses (§4.4 + Phase 3 perf).
  const parsed = React.useMemo(() => parseXml(data), [data]);
  const root = parsed.root;
  const parseError = parsed.error;

  const expandDepthRef = React.useRef(expandDepth);
  // First-mount-only depth (§4.2): the wrapper owns reconciliation after mount,
  // so later `expandDepth` prop changes never reset the tree.
  const maxDepthRef = React.useRef(maxDepth);
  maxDepthRef.current = maxDepth;

  const rootRef = React.useRef<XmlNode | null>(null);
  rootRef.current = root;

  const defaultExpanded = React.useCallback(() => {
    const next = new Set<string>();
    const r = rootRef.current;
    if (!r) return next;
    walkExpandable(r, [r.name], 0, maxDepthRef.current, (path) => {
      if (path.length <= expandDepthRef.current) next.add(pathKey(path));
    });
    return next;
  }, []);

  const allExpandable = React.useCallback(() => {
    const next = new Set<string>();
    const r = rootRef.current;
    if (!r) return next;
    walkExpandable(r, [r.name], 0, maxDepthRef.current, (path) => {
      next.add(pathKey(path));
    });
    return next;
  }, []);

  // Uncontrolled only: initialise expansion on first mount + document change.
  // Controlled mode skips this — the wrapper owns `expanded` (§4.2).
  const docName = root?.name ?? "";
  React.useEffect(() => {
    if (isControlled) return;
    setInternalExpanded(defaultExpanded());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [docName, isControlled]);

  // Search behaviour splits by mode (§4.5 search isolation):
  // - uncontrolled: legacy stock behaviour (expand-all on search, defaults on clear).
  // - controlled: ephemeral overlay; the wrapper's set is never overwritten.
  React.useEffect(() => {
    if (isControlled) {
      if (!search) {
        setSearchOverlay(null);
        return;
      }
      setSearchOverlay(allExpandable());
      return;
    }
    if (!search) {
      setInternalExpanded(defaultExpanded());
      return;
    }
    setInternalExpanded(allExpandable());
  }, [search, defaultExpanded, allExpandable, isControlled]);

  const effectiveExpanded = React.useMemo<Set<string>>(
    () =>
      isControlled
        ? (searchOverlay ?? controlledExpanded ?? new Set<string>())
        : internalExpanded,
    [isControlled, searchOverlay, controlledExpanded, internalExpanded],
  );

  const isExpanded = React.useCallback(
    (path: string[]) => effectiveExpanded.has(pathKey(path)),
    [effectiveExpanded],
  );

  const toggle = React.useCallback(
    (path: string[]) => {
      const k = pathKey(path);
      if (isControlled) {
        if (searchOverlay) {
          // Toggle inside the ephemeral search overlay; wrapper state untouched.
          const next = new Set(searchOverlay);
          if (next.has(k)) next.delete(k);
          else next.add(k);
          setSearchOverlay(next);
          return;
        }
        const next = new Set(controlledExpanded ?? new Set<string>());
        if (next.has(k)) next.delete(k);
        else next.add(k);
        onExpandedChange?.(next);
        return;
      }
      setInternalExpanded((prev) => {
        const next = new Set(prev);
        if (next.has(k)) next.delete(k);
        else next.add(k);
        return next;
      });
    },
    [isControlled, searchOverlay, controlledExpanded, onExpandedChange],
  );

  function expandAll() {
    const next = allExpandable();
    if (isControlled) {
      if (searchOverlay) {
        setSearchOverlay(next);
        return;
      }
      onExpandedChange?.(next);
      return;
    }
    setInternalExpanded(next);
  }

  function collapseAll() {
    if (isControlled) {
      if (searchOverlay) {
        setSearchOverlay(new Set());
        return;
      }
      onExpandedChange?.(new Set());
      return;
    }
    setInternalExpanded(new Set());
  }

  const matchesSearch = React.useCallback(
    (node: XmlNode): boolean => {
      if (!search) return true;
      const term = search.toLowerCase();
      const walk = (n: XmlNode): boolean => {
        if (n.type === "element") {
          if (n.name.toLowerCase().includes(term)) return true;
          if (n.attributes.some((a) => a.name.toLowerCase().includes(term) || a.value.toLowerCase().includes(term)))
            return true;
          return n.children.some(walk);
        }
        return n.text.toLowerCase().includes(term);
      };
      return walk(node);
    },
    [search],
  );

  const copyValue = React.useCallback(
    (value: string, path: string[]) => {
      const k = pathKey(path);
      void navigator.clipboard?.writeText(value).then(
        () => {
          setCopiedPath(k);
          setTimeout(() => setCopiedPath((cur) => (cur === k ? null : cur)), 1500);
        },
        () => {},
      );
      onCopy?.(value, k);
    },
    [onCopy],
  );

  const effectiveRootLabel = rootLabel ?? root?.name ?? "XML";
  const elementCount = React.useMemo(() => (root ? countElements(root) : 0), [root]);
  const depthClipped = React.useMemo(
    () => (root ? isDepthClipped(root, maxDepth) : false),
    [root, maxDepth],
  );
  const rootPath = React.useMemo(() => (root ? [root.name] : []), [root]);

  return (
    <div
      ref={ref}
      data-xml-tree-view
      className={cn("flex min-h-0 flex-col rounded-md border border-border bg-card", className)}
      {...rest}
    >
      {showToolbar || showSearch ? (
        <div className="flex h-9 shrink-0 items-center gap-1 border-b border-border px-2">
          <CodeXml className="text-muted-foreground size-3.5" aria-hidden />
          <span className="truncate font-mono text-xs">{effectiveRootLabel}</span>
          <span className="text-muted-foreground font-mono text-xs">
            {elementCount} {elementCount === 1 ? "element" : "elements"}
          </span>
          {depthClipped ? (
            <span
              className="text-muted-foreground font-mono text-xs"
              title={`Tree deeper than maxDepth ${maxDepth}`}
            >
              · depth-clipped at {maxDepth}
            </span>
          ) : null}
          <div className="ml-auto flex items-center gap-1">
            {showSearch ? (
              <label className="relative flex items-center">
                <Search
                  className="text-muted-foreground pointer-events-none absolute left-1.5 size-3"
                  aria-hidden
                />
                <input
                  type="search"
                  aria-label="Filter XML tree"
                  placeholder="Filter"
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                  className="border-input bg-background h-6 w-28 rounded-md border pr-1 pl-6 text-xs"
                />
              </label>
            ) : null}
            {showToolbar ? (
              <>
                <button
                  type="button"
                  aria-label="Expand all"
                  title="Expand all"
                  className="hover:bg-muted rounded p-1"
                  onClick={expandAll}
                >
                  <UnfoldVertical className="size-3.5" aria-hidden />
                </button>
                <button
                  type="button"
                  aria-label="Collapse all"
                  title="Collapse all"
                  className="hover:bg-muted rounded p-1"
                  onClick={collapseAll}
                >
                  <FoldVertical className="size-3.5" aria-hidden />
                </button>
              </>
            ) : null}
          </div>
        </div>
      ) : null}
      {parseError || !root ? (
        <p role="alert" className="text-muted-foreground flex items-center gap-1.5 p-3 font-mono text-xs">
          <AlertCircle className="size-3.5 shrink-0 text-red-700" aria-hidden />
          {parseError ?? "Empty XML"}
        </p>
      ) : (
        <div className="pane-scroll min-h-0 flex-1 overflow-auto p-2" role="tree" aria-label={effectiveRootLabel}>
          <MemoXmlTreeNode
            node={root}
            path={rootPath}
            isRoot
            search={search}
            maxDepth={maxDepth}
            matchesSearch={matchesSearch}
            isExpanded={isExpanded}
            toggle={toggle}
            tagColor={tagColor}
            attrNameColor={attrNameColor}
            attrValueColor={attrValueColor}
            textColor={textColor}
            commentColor={commentColor}
            punctColor={punctColor}
            copiedPath={copiedPath}
            onCopy={copyValue}
          />
        </div>
      )}
    </div>
  );
});

XmlTreeView.displayName = "XmlTreeView";

export { XmlTreeView };
