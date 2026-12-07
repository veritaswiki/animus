import { t } from "../i18n/index.js";
import { el } from "../store.js";
import { copyTextWithFallback } from "./feedback.js";

function appendText(parent, text) {
  if (!text) return;
  if (typeof document.createTextNode === "function") {
    parent.appendChild(document.createTextNode(text));
  } else {
    const span = document.createElement("span");
    span.textContent = text;
    parent.appendChild(span);
  }
}

function isSafeHttpUrl(raw) {
  try {
    const u = new URL(raw);
    return u.protocol === "https:" || u.protocol === "http:";
  } catch {
    return false;
  }
}

function appendInline(parent, text) {
  const tokenRe = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\*[^*\n]+\*|\[([^\]\n]+)\]\(([^)\s]+)\))/g;
  let lastIdx = 0;
  let match;
  while ((match = tokenRe.exec(text)) !== null) {
    if (match.index > lastIdx) {
      appendText(parent, text.slice(lastIdx, match.index));
    }
    const tok = match[0];
    if (tok.startsWith("`")) {
      const code = document.createElement("code");
      code.className = "md-inline-code";
      code.textContent = tok.slice(1, -1);
      parent.appendChild(code);
    } else if (tok.startsWith("**")) {
      const strong = document.createElement("strong");
      strong.textContent = tok.slice(2, -2);
      parent.appendChild(strong);
    } else if (tok.startsWith("*")) {
      const em = document.createElement("em");
      em.textContent = tok.slice(1, -1);
      parent.appendChild(em);
    } else if (tok.startsWith("[")) {
      const label = match[2] || tok;
      const href = match[3] || "";
      if (isSafeHttpUrl(href)) {
        const a = document.createElement("a");
        a.href = href;
        a.target = "_blank";
        a.rel = "noopener noreferrer";
        a.textContent = label;
        parent.appendChild(a);
      } else {
        appendText(parent, label);
      }
    }
    lastIdx = match.index + tok.length;
  }
  if (lastIdx < text.length) {
    appendText(parent, text.slice(lastIdx));
  }
}

function parseTableRow(line) {
  const trimmed = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  return trimmed.split("|").map((cell) => cell.trim());
}

function isTableSeparator(line) {
  return /^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)+\|?\s*$/.test(line);
}

export function parseStreamingMarkdownBlocks(source) {
  const lines = String(source || "").replace(/\r\n/g, "\n").split("\n");
  const blocks = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i += 1;
      continue;
    }

    const fenceMatch = line.match(/^```([A-Za-z0-9_+#.-]*)\s*$/);
    if (fenceMatch) {
      const lang = fenceMatch[1] || "text";
      const codeLines = [];
      let closed = false;
      i += 1;
      while (i < lines.length) {
        if (/^```\s*$/.test(lines[i])) {
          closed = true;
          i += 1;
          break;
        }
        codeLines.push(lines[i]);
        i += 1;
      }
      const code = codeLines.join("\n");
      blocks.push({
        type: "code",
        lang,
        code,
        closed,
        sig: `code:${lang}:${closed}:${code}`,
      });
      continue;
    }

    if (/^(\*{3,}|-{3,}|_{3,})\s*$/.test(line.trim())) {
      blocks.push({ type: "hr", sig: "hr" });
      i += 1;
      continue;
    }

    const headMatch = line.match(/^(#{1,4})\s+(.+)$/);
    if (headMatch) {
      const level = headMatch[1].length;
      const text = headMatch[2].trim();
      blocks.push({ type: "heading", level, text, sig: `h${level}:${text}` });
      i += 1;
      continue;
    }

    if (line.trimStart().startsWith(">")) {
      const qLines = [];
      while (i < lines.length && lines[i].trimStart().startsWith(">")) {
        qLines.push(lines[i].trimStart().replace(/^>\s?/, ""));
        i += 1;
      }
      const text = qLines.join("\n");
      blocks.push({ type: "quote", text, sig: `q:${text}` });
      continue;
    }

    if (
      line.includes("|") &&
      i + 1 < lines.length &&
      isTableSeparator(lines[i + 1])
    ) {
      const headers = parseTableRow(line);
      i += 2;
      const rows = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) {
        rows.push(parseTableRow(lines[i]));
        i += 1;
      }
      const raw = JSON.stringify({ headers, rows });
      blocks.push({ type: "table", headers, rows, sig: `tbl:${raw}` });
      continue;
    }

    const ulMatch = line.match(/^\s*[-*+]\s+(.+)$/);
    const olMatch = line.match(/^\s*\d+\.\s+(.+)$/);
    if (ulMatch || olMatch) {
      const ordered = Boolean(olMatch);
      const items = [];
      const itemRe = ordered ? /^\s*\d+\.\s+(.+)$/ : /^\s*[-*+]\s+(.+)$/;
      while (i < lines.length) {
        const m = lines[i].match(itemRe);
        if (!m) break;
        items.push(m[1]);
        i += 1;
      }
      blocks.push({
        type: "list",
        ordered,
        items,
        sig: `${ordered ? "ol" : "ul"}:${items.join("\u0001")}`,
      });
      continue;
    }

    const pLines = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^```/.test(lines[i]) &&
      !/^#{1,4}\s+/.test(lines[i]) &&
      !lines[i].trimStart().startsWith(">") &&
      !/^\s*(?:[-*+]|\d+\.)\s+/.test(lines[i]) &&
      !(lines[i].includes("|") && i + 1 < lines.length && isTableSeparator(lines[i + 1]))
    ) {
      pLines.push(lines[i]);
      i += 1;
    }
    const text = pLines.join("\n");
    blocks.push({ type: "paragraph", text, sig: `p:${text}` });
  }

  return blocks;
}

function buildBlockNode(block, onOpenArtifact) {
  switch (block.type) {
    case "heading": {
      const h = document.createElement(`h${block.level}`);
      appendInline(h, block.text);
      return h;
    }
    case "hr":
      return document.createElement("hr");
    case "quote": {
      const bq = document.createElement("blockquote");
      appendInline(bq, block.text);
      return bq;
    }
    case "list": {
      const list = document.createElement(block.ordered ? "ol" : "ul");
      for (const item of block.items) {
        const li = document.createElement("li");
        appendInline(li, item);
        list.appendChild(li);
      }
      return list;
    }
    case "table": {
      const wrap = document.createElement("div");
      wrap.className = "table-wrap md-table-wrap";
      const table = document.createElement("table");
      table.className = "genui-table";
      const thead = document.createElement("thead");
      const trH = document.createElement("tr");
      for (const col of block.headers) {
        const th = document.createElement("th");
        appendInline(th, col);
        trH.appendChild(th);
      }
      thead.appendChild(trH);
      table.appendChild(thead);
      const tbody = document.createElement("tbody");
      for (const row of block.rows) {
        const tr = document.createElement("tr");
        for (const cell of row) {
          const td = document.createElement("td");
          appendInline(td, cell);
          tr.appendChild(td);
        }
        tbody.appendChild(tr);
      }
      table.appendChild(tbody);
      wrap.appendChild(table);
      return wrap;
    }
    case "code": {
      const box = el("div", "code-block");
      if (box.dataset) {
        box.dataset.lang = block.lang || "text";
      }
      const head = el("div", "code-head");
      const pre = el("pre", "code-pre");
      const codeEl = el("code", "", block.code);
      pre.appendChild(codeEl);

      const acts = el("div", "code-head-actions");
      if (onOpenArtifact) {
        const previewBtn = el("button", "code-head-btn", t("chat.previewArtifact"));
        previewBtn.type = "button";
        previewBtn.addEventListener("click", () => {
          const currentLang = box.dataset?.lang || block.lang || "text";
          onOpenArtifact({
            kind: "code",
            title: t("artifact.codeSnippet", { lang: currentLang || "code" }),
            language: currentLang,
            code: codeEl.textContent || "",
          });
        });
        acts.appendChild(previewBtn);
      }
      const copyBtn = el("button", "code-head-btn", t("chat.copy"));
      copyBtn.type = "button";
      copyBtn.addEventListener("click", async () => {
        const outcome = await copyTextWithFallback(codeEl.textContent || "", codeEl);
        if (outcome === "empty") return;
        copyBtn.textContent = outcome === "copied" ? t("chat.copied") : t("chat.copyManual");
        setTimeout(() => {
          copyBtn.textContent = t("chat.copy");
        }, outcome === "copied" ? 1400 : 2200);
      });
      acts.appendChild(copyBtn);
      head.append(el("span", "truncate", block.lang || "code"), acts);
      box.append(head, pre);
      return box;
    }
    case "paragraph":
    default: {
      const p = document.createElement("p");
      appendInline(p, block.text || "");
      return p;
    }
  }
}

export function patchStreamingMarkdown(container, markdownText, onOpenArtifact = null) {
  if (!container) return;
  const blocks = parseStreamingMarkdownBlocks(markdownText);
  const stateList = container.__mdBlocks || [];

  let i = 0;
  while (i < blocks.length) {
    const blk = blocks[i];
    const prev = stateList[i];
    if (prev && prev.sig === blk.sig) {
      i += 1;
      continue;
    }

    if (prev && prev.type === "code" && blk.type === "code" && prev.lang === blk.lang) {
      const codeNode = prev.node.querySelector?.("code");
      if (codeNode) {
        codeNode.textContent = blk.code;
        if (prev.node.dataset) {
          prev.node.dataset.lang = blk.lang || "text";
        }
        prev.sig = blk.sig;
        i += 1;
        continue;
      }
    }

    const nextNode = buildBlockNode(blk, onOpenArtifact);
    if (prev && prev.node && prev.node.parentNode === container) {
      if (typeof container.replaceChild === "function") {
        container.replaceChild(nextNode, prev.node);
      } else {
        prev.node.remove?.();
        container.appendChild(nextNode);
      }
    } else {
      container.appendChild(nextNode);
    }
    stateList[i] = { sig: blk.sig, type: blk.type, lang: blk.lang, node: nextNode };
    i += 1;
  }

  while (stateList.length > blocks.length) {
    const removed = stateList.pop();
    removed?.node?.remove?.();
  }
  container.__mdBlocks = stateList;
}
