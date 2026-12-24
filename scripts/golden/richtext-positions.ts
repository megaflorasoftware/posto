// Converts ProseMirror positions (text measured in UTF-16 code units) to the
// positions the Rust editor uses (text measured in UTF-8 bytes), and back.
// Node boundaries count 1 in both; only text inside text nodes differs.

import type { Node as PmNode } from "@tiptap/pm/model";

function isHighSurrogate(code: number): boolean {
  return code >= 0xd800 && code <= 0xdbff;
}

/** UTF-8 byte length of a JS string, counting lone surrogates as 3 bytes
 * (what WTF-8 would use); lone surrogates should not occur in fixtures. */
export function utf8Length(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (isHighSurrogate(code) && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i++;
      } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}

/** Sum, over the text that precedes `pos`, of (UTF-8 bytes - UTF-16 units). */
function delta(node: PmNode, contentStart: number, pos: number): number {
  let total = 0;
  let offset = contentStart;
  for (let i = 0; i < node.childCount && offset < pos; i++) {
    const child = node.child(i);
    if (child.isText) {
      const text = child.text ?? "";
      const units = Math.min(pos - offset, text.length);
      if (units > 0 && units < text.length && isHighSurrogate(text.charCodeAt(units - 1))) {
        throw new Error(`position ${pos} splits a surrogate pair in ${JSON.stringify(text)}`);
      }
      total += utf8Length(text.slice(0, units)) - units;
    } else if (!child.isLeaf) {
      total += delta(child, offset + 1, pos);
    }
    offset += child.nodeSize;
  }
  return total;
}

/** ProseMirror position to UTF-8 byte position in `doc`. */
export function pmToByte(doc: PmNode, pos: number): number {
  if (!Number.isInteger(pos) || pos < 0 || pos > doc.content.size) {
    throw new Error(`position ${pos} outside document of size ${doc.content.size}`);
  }
  return pos + delta(doc, 0, pos);
}

/** UTF-8 byte position to ProseMirror position in `doc`; throws when the byte
 * position falls inside a character. Used to check pmToByte round trips. */
export function byteToPm(doc: PmNode, bytePos: number): number {
  // Positions are monotonic, so a binary search over PM positions works.
  let low = 0;
  let high = doc.content.size;
  while (low <= high) {
    const mid = (low + high) >> 1;
    let byte: number;
    let splitsPair = false;
    try {
      byte = pmToByte(doc, mid);
    } catch {
      // Inside a surrogate pair: place it halfway through the character's
      // four bytes so the search still moves the right way.
      byte = pmToByte(doc, mid - 1) + 2;
      splitsPair = true;
    }
    if (byte === bytePos && !splitsPair) return mid;
    if (byte < bytePos) low = mid + 1;
    else high = mid - 1;
  }
  throw new Error(`byte position ${bytePos} is not a character boundary`);
}
