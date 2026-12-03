'use client';

import * as React from "react";
import { Check, ChevronDown, ChevronRight, Copy } from "lucide-react";

import { cn } from "@/lib/utils.ts";
import { childEntries, isExpandable, pathKey, serializeXml, type XmlNode } from "./types.ts";

export interface XmlTreeNodeProps {
  node: XmlNode;
  path: string[];
  isRoot?: boolean;
  search?: string;
  maxDepth?: number;
  matchesSearch: (node: XmlNode) => boolean;
  isExpanded: (path: string[]) => boolean;
  toggle: (path: string[]) => void;
  tagColor: string;
  attrNameColor: string;
  attrValueColor: string;
  textColor: string;
  commentColor: string;
  punctColor: string;
  copiedPath?: string | null;
  onCopy?: (value: string, path: string[]) => void;
}

function XmlTreeNode(props: XmlTreeNodeProps): React.ReactElement {
  const {
    node,
    path,
    isRoot = false,
    search = "",
    maxDepth = 100,
    matchesSearch,
    isExpanded,
    toggle,
    tagColor,
    attrNameColor,
    attrValueColor,
    textColor,
    commentColor,
    punctColor,
    copiedPath,
    onCopy,
  } = props;

  const depth = path.length;
  const key = pathKey(path);
  const indent = (isRoot ? depth : depth + 1) * 14;

  const getTreeRows = React.useCallback((from: HTMLElement) => {
    const tree = from.closest('[role="tree"]');
    if (!tree) return [] as HTMLElement[];
    return Array.from(tree.querySelectorAll<HTMLElement>("[data-tree-row]"));
  }, []);

  const focusRow = React.useCallback((row: HTMLElement | null | undefined) => {
    if (row) row.focus();
  }, []);

  if (node.type === "text") {
    return (
      <div
        data-tree-row
        data-tree-id={key}
        tabIndex={0}
        className="group hover:bg-accent/40 -mx-1 flex items-center gap-0.5 rounded px-1 py-0.5"
        style={{ paddingLeft: `${indent}px` }}
      >
        <span className={cn("truncate font-mono text-xs", textColor)}>{node.text}</span>
      </div>
    );
  }

  if (node.type === "comment") {
    return (
      <div
        data-tree-row
        data-tree-id={key}
        tabIndex={0}
        className="group hover:bg-accent/40 -mx-1 flex items-center gap-0.5 rounded px-1 py-0.5"
        style={{ paddingLeft: `${indent}px` }}
      >
        <span className={cn("truncate font-mono text-xs italic select-none", commentColor)}>
          &lt;!--{node.text}--&gt;
        </span>
        {renderCopyBtn()}
      </div>
    );
  }

  if (node.type === "cdata") {
    return (
      <div
        data-tree-row
        data-tree-id={key}
        tabIndex={0}
        className="group hover:bg-accent/40 -mx-1 flex items-center gap-0.5 rounded px-1 py-0.5"
        style={{ paddingLeft: `${indent}px` }}
      >
        <span className={cn("shrink-0 select-none", punctColor)}>&lt;![CDATA[</span>
        <span className={cn("truncate font-mono text-xs", textColor)}>{node.text}</span>
        <span className={cn("shrink-0 select-none", punctColor)}>]]&gt;</span>
        {renderCopyBtn()}
      </div>
    );
  }

  const expandable = isExpandable(node);
  const open = expandable && isExpanded(path);
  const entries = open ? childEntries(node, path) : [];
  const childCount = node.children.filter((c) => c.type === "element").length;
  const collapsedPreview =
    node.children.length === 1 && node.children[0]?.type === "text"
      ? node.children[0].text.slice(0, 60)
      : childCount > 0
        ? `${childCount} ${childCount === 1 ? "child" : "children"}`
        : "";

  const dimmed = search ? !matchesSearch(node) : false;

  function renderCopyBtn() {
    if (!onCopy) return null;
    const copied = copiedPath === key;
    return (
      <button
        type="button"
        aria-label={`Copy ${node.name || node.type}`}
        className="ml-1 hidden shrink-0 rounded p-0.5 group-hover:inline-flex"
        onClick={(e) => {
          e.stopPropagation();
          onCopy(serializeXml(node), path);
        }}
      >
        {copied ? <Check className="size-3" aria-hidden /> : <Copy className="size-3" aria-hidden />}
      </button>
    );
  }

  function handleRowKeydown(e: React.KeyboardEvent<HTMLElement>) {
    const target = e.currentTarget;
    if (e.key === "Enter" || e.key === " ") {
      if (expandable) {
        e.preventDefault();
        toggle(path);
      }
      return;
    }
    if (e.key === "ArrowRight") {
      e.preventDefault();
      if (expandable && !open) toggle(path);
      return;
    }
    if (e.key === "ArrowLeft") {
      e.preventDefault();
      if (expandable && open) toggle(path);
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const rows = getTreeRows(target);
      const idx = rows.indexOf(target);
      if (idx < 0) return;
      focusRow(e.key === "ArrowDown" ? rows[idx + 1] : rows[idx - 1]);
      return;
    }
    if (e.key === "Home") {
      e.preventDefault();
      const rows = getTreeRows(target);
      focusRow(rows[0]);
      return;
    }
    if (e.key === "End") {
      e.preventDefault();
      const rows = getTreeRows(target);
      focusRow(rows[rows.length - 1]);
    }
  }

  return (
    <div className={cn(dimmed && "opacity-40")}>
      <div
        data-tree-row
        data-tree-id={key}
        tabIndex={0}
        role="treeitem"
        aria-expanded={expandable ? open : undefined}
        aria-label={node.name}
        className="group hover:bg-accent/40 -mx-1 flex cursor-pointer items-center gap-0.5 rounded px-1 py-0.5 focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
        style={{ paddingLeft: `${indent}px` }}
        onClick={() => {
          if (expandable) toggle(path);
        }}
        onKeyDown={handleRowKeydown}
      >
        <span className="inline-flex size-4 shrink-0 items-center justify-center" aria-hidden>
          {expandable ? (
            open ? (
              <ChevronDown className="text-muted-foreground size-3.5" />
            ) : (
              <ChevronRight className="text-muted-foreground size-3.5" />
            )
          ) : null}
        </span>
        <span className={cn("select-none", punctColor)}>&lt;</span>
        <span className={cn("font-mono text-xs font-medium", tagColor)}>{node.name}</span>
        {node.attributes.map((attr) => (
          <span key={attr.name} className="truncate font-mono text-xs">
            <span className={attrNameColor}> {attr.name}</span>
            <span className={punctColor}>=</span>
            <span className={attrValueColor}>&quot;{attr.value}&quot;</span>
          </span>
        ))}
        <span className={cn("select-none", punctColor)}>{open || expandable ? ">" : " />"}</span>
        {!open && collapsedPreview ? (
          <span className="text-muted-foreground ml-1 truncate font-mono text-xs select-none">
            {collapsedPreview}
          </span>
        ) : null}
        {renderCopyBtn()}
      </div>

      {open ? (
        <div role="group">
          {entries.map((entry) => (
            <XmlTreeNode
              key={entry.segment}
              node={entry.child}
              path={entry.path}
              isRoot={false}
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
              onCopy={onCopy}
            />
          ))}
          <div
            className="-mx-1 flex items-center gap-0.5 rounded px-1 py-0.5 font-mono text-xs select-none"
            style={{ paddingLeft: `${indent}px` }}
            aria-hidden
          >
            <span className="inline-flex size-4 shrink-0 items-center justify-center" aria-hidden />
            <span className={cn("select-none", punctColor)}>&lt;/</span>
            <span className={cn("font-mono text-xs font-medium", tagColor)}>{node.name}</span>
            <span className={cn("select-none", punctColor)}>&gt;</span>
          </div>
        </div>
      ) : null}
    </div>
  );
}

const MemoXmlTreeNode = React.memo(XmlTreeNode);

export { XmlTreeNode, MemoXmlTreeNode };
