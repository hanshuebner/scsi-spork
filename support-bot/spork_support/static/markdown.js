// The Markdown the assistant writes, as DOM nodes. Text only ever becomes
// text nodes, and links only lead to http and https addresses.

const INLINE =
  /`([^`\n]+)`|\*\*([^*\n]+(?:\*[^*\n]+)*)\*\*|\*([^*\s][^*\n]*)\*|\[([^\]\n]+)\]\((https?:\/\/[^\s)]+)\)|(https?:\/\/[^\s<>)\]]*[^\s<>)\].,;:!?'"])/g;

function make(tag, ...children) {
  const e = document.createElement(tag);
  e.append(...children);
  return e;
}

function link(address, ...children) {
  const a = make("a", ...children);
  a.href = address;
  a.target = "_blank";
  a.rel = "noopener noreferrer";
  return a;
}

function inline(text) {
  const out = document.createDocumentFragment();
  let at = 0;
  for (const m of text.matchAll(INLINE)) {
    out.append(text.slice(at, m.index));
    at = m.index + m[0].length;
    if (m[1]) out.append(make("code", m[1]));
    else if (m[2]) out.append(make("strong", inline(m[2])));
    else if (m[3]) out.append(make("em", inline(m[3])));
    else if (m[4]) out.append(link(m[5], m[4]));
    else out.append(link(m[6], m[6]));
  }
  out.append(text.slice(at));
  return out;
}

const FENCE = /^\s*(```+|~~~+)/;
const HEADING = /^#{1,6}\s+(.*)/;
const BULLET = /^\s*[-*+]\s+(.*)/;
const NUMBER = /^\s*(\d+)[.)]\s+(.*)/;

const indent = (line) => line.length - line.trimStart().length;

function blocks(lines) {
  const out = document.createDocumentFragment();
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const fence = line.match(FENCE);
    if (!line.trim()) {
      i++;
    } else if (fence) {
      const by = indent(line);
      const code = [];
      for (i++; i < lines.length && !lines[i].trim().startsWith(fence[1]); i++) {
        code.push(lines[i].slice(Math.min(by, indent(lines[i]))));
      }
      i++;
      out.append(make("pre", make("code", code.join("\n"))));
    } else if (HEADING.test(line)) {
      out.append(make("h3", inline(line.match(HEADING)[1])));
      i++;
    } else if (BULLET.test(line) || NUMBER.test(line)) {
      const number = line.match(NUMBER);
      const kind = number ? NUMBER : BULLET;
      const list = make(number ? "ol" : "ul");
      if (number) list.start = Number(number[1]);
      const by = indent(line);
      while (i < lines.length && indent(lines[i]) === by && kind.test(lines[i])) {
        // What follows with a deeper indent belongs to the entry.
        const entry = [lines[i++].match(kind).at(-1)];
        while (i < lines.length && (lines[i].trim() ? indent(lines[i]) > by : true)) {
          entry.push(lines[i++]);
        }
        list.append(make("li", blocks(entry)));
      }
      out.append(list);
    } else {
      const text = [];
      while (
        i < lines.length && lines[i].trim() &&
        !(text.length && [FENCE, HEADING, BULLET, NUMBER].some((r) => r.test(lines[i])))
      ) {
        text.push(lines[i++].trim());
      }
      const p = make("p");
      text.forEach((t, n) => p.append(...(n ? [make("br")] : []), inline(t)));
      out.append(p);
    }
  }
  return out;
}

export function markdown(text) {
  return blocks(text.split("\n"));
}
