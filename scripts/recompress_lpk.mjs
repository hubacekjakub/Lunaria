#!/usr/bin/env node
// Offline lossless .lpk v1 re-compressor using Node's built-in libzstd (level 22).
// Produces standard Zstd frames decoded identically by pure-Rust `ruzstd` in native + WASM.

import fs from 'node:fs';
import zlib from 'node:zlib';

const MAGIC = Buffer.from('LUNARIA\0', 'ascii');
const HEADER_BYTES = 128;
const ENTRY_BYTES = 32;
const COMP_NONE = 0;
const COMP_ZSTD = 1;
const LEVEL = Number(process.env.LPK_ZSTD_LEVEL || 22);

// Precompute IEEE 802.3 CRC32 table (matches `crc32fast::hash`).
const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let k = 0; k < 8; k++) {
    c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  CRC_TABLE[i] = c >>> 0;
}

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pad8(n) {
  return (n + 7) & ~7;
}

function recompressFile(filePath) {
  const src = fs.readFileSync(filePath);
  if (src.length < HEADER_BYTES) {
    throw new Error(`${filePath}: truncated header (${src.length} bytes)`);
  }
  if (!src.subarray(0, 8).equals(MAGIC)) {
    throw new Error(`${filePath}: invalid LPK magic`);
  }
  const version = src.readUInt16LE(0x08);
  if (version !== 1) {
    throw new Error(`${filePath}: unsupported version ${version}`);
  }
  const storedHeaderCrc = src.readUInt32LE(0x0c);
  const hdrCopy = Buffer.from(src.subarray(0, HEADER_BYTES));
  hdrCopy.writeUInt32LE(0, 0x0c);
  const computedHeaderCrc = crc32(hdrCopy);
  if (storedHeaderCrc !== computedHeaderCrc) {
    throw new Error(
      `${filePath}: header CRC mismatch (stored ${storedHeaderCrc.toString(16)}, computed ${computedHeaderCrc.toString(16)})`
    );
  }

  const tocOffset = Number(src.readBigUInt64LE(0x50));
  const sectionCount = src.readUInt32LE(0x58);

  const payloads = [];
  const entries = [];

  for (let i = 0; i < sectionCount; i++) {
    const eOff = tocOffset + i * ENTRY_BYTES;
    const kind = src.readUInt16LE(eOff + 0x00);
    const comp = src.readUInt16LE(eOff + 0x02);
    const storedCrc = src.readUInt32LE(eOff + 0x04);
    const offset = Number(src.readBigUInt64LE(eOff + 0x08));
    const storedLen = Number(src.readBigUInt64LE(eOff + 0x10));
    const rawLen = Number(src.readBigUInt64LE(eOff + 0x18));

    const chunk = src.subarray(offset, offset + storedLen);
    if (crc32(chunk) !== storedCrc) {
      throw new Error(`${filePath}: section ${kind} CRC mismatch`);
    }

    let outChunk = chunk;
    let outComp = comp;
    if (comp === COMP_ZSTD) {
      const raw = zlib.zstdDecompressSync(chunk);
      if (raw.length !== rawLen) {
        throw new Error(`${filePath}: section ${kind} rawLen mismatch (${raw.length} != ${rawLen})`);
      }
      const recompressed = zlib.zstdCompressSync(raw, {
        params: {
          [zlib.constants.ZSTD_c_compressionLevel]: LEVEL,
          // Keep windowLog <= 20 (1 MB) so streaming WASM decoders use minimal RAM.
          [zlib.constants.ZSTD_c_windowLog]: 20,
        },
      });
      if (recompressed.length < chunk.length) {
        outChunk = recompressed;
      }
    } else if (comp === COMP_NONE && chunk.length > 256) {
      const compressed = zlib.zstdCompressSync(chunk, {
        params: {
          [zlib.constants.ZSTD_c_compressionLevel]: LEVEL,
          // Keep windowLog <= 20 (1 MB) so streaming WASM decoders use minimal RAM.
          [zlib.constants.ZSTD_c_windowLog]: 20,
        },
      });
      if (compressed.length < chunk.length) {
        outChunk = compressed;
        outComp = COMP_ZSTD;
      }
    }

    payloads.push(outChunk);
    entries.push({ kind, comp: outComp, crc: crc32(outChunk), storedLen: outChunk.length, rawLen });
  }

  let cursor = pad8(HEADER_BYTES + sectionCount * ENTRY_BYTES);
  const tocBuf = Buffer.alloc(sectionCount * ENTRY_BYTES);
  const offsets = [];
  for (let i = 0; i < sectionCount; i++) {
    const e = entries[i];
    offsets.push(cursor);
    tocBuf.writeUInt16LE(e.kind, i * ENTRY_BYTES + 0x00);
    tocBuf.writeUInt16LE(e.comp, i * ENTRY_BYTES + 0x02);
    tocBuf.writeUInt32LE(e.crc, i * ENTRY_BYTES + 0x04);
    tocBuf.writeBigUInt64LE(BigInt(cursor), i * ENTRY_BYTES + 0x08);
    tocBuf.writeBigUInt64LE(BigInt(e.storedLen), i * ENTRY_BYTES + 0x10);
    tocBuf.writeBigUInt64LE(BigInt(e.rawLen), i * ENTRY_BYTES + 0x18);
    cursor = pad8(cursor + e.storedLen);
  }

  const out = Buffer.alloc(cursor);
  src.copy(out, 0, 0, HEADER_BYTES);
  out.writeBigUInt64LE(BigInt(HEADER_BYTES), 0x50);
  tocBuf.copy(out, HEADER_BYTES);
  for (let i = 0; i < sectionCount; i++) {
    payloads[i].copy(out, offsets[i]);
  }
  out.writeUInt32LE(0, 0x0c);
  out.writeUInt32LE(crc32(out.subarray(0, HEADER_BYTES)), 0x0c);

  const tmpPath = `${filePath}.tmp`;
  fs.writeFileSync(tmpPath, out);
  fs.renameSync(tmpPath, filePath);

  return { before: src.length, after: out.length };
}

const files = process.argv.slice(2);
if (files.length === 0) {
  console.error('Usage: node scripts/recompress_lpk.mjs <pack.lpk> [...]');
  process.exit(1);
}

console.log(`Re-compressing ${files.length} .lpk v1 pack(s) with zstd level ${LEVEL} (windowLog=20)...`);
let totalBefore = 0;
let totalAfter = 0;
for (const f of files) {
  const { before, after } = recompressFile(f);
  totalBefore += before;
  totalAfter += after;
  const pct = (100 * (1 - after / before)).toFixed(1);
  console.log(
    `  ${f}: ${(before / 1048576).toFixed(2)} MB -> ${(after / 1048576).toFixed(2)} MB (-${pct}%)`
  );
}
const totalPct = (100 * (1 - totalAfter / totalBefore)).toFixed(1);
console.log(
  `TOTAL: ${(totalBefore / 1048576).toFixed(2)} MB -> ${(totalAfter / 1048576).toFixed(2)} MB (-${totalPct}%)`
);
