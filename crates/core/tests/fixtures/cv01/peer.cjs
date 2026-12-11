// First-party CV01 interoperability peer, not an execution adapter.
"use strict";
const fs = require("node:fs");
const { TextDecoder } = require("node:util");
const FRAME = 2 * 1024 * 1024, PAYLOAD = 1024 * 1024, NODES = 16384;
// ignoreBOM=true means the BOM is kept as data.
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const fail = () => { throw new Error("CV01 rejected"); };
class Reader {
    constructor(frame) {
        if (frame.length > FRAME || !frame.subarray(0,4).equals(Buffer.from("CV01"))) fail();
        this.frame = frame; this.pos = 4; this.nodes = 0; this.payload = 0;
    }
    take(n) {
        if (n > this.frame.length - this.pos) fail();
        const v = this.frame.subarray(this.pos, this.pos + n); this.pos += n; return v;
    }
    count() { return this.take(4).readUInt32BE(0); }
    account(n) { this.payload += n; if (this.payload > PAYLOAD) fail(); }
    blob(max = PAYLOAD) {
        const n = this.count(); if (n > max) fail();
        this.account(n); return this.take(n);
    }
    value(depth = 0) {
        if (++this.nodes > NODES || depth > 8) fail();
        const tag = this.take(1)[0];
        if (tag === 0) return null;
        if (tag === 1 || tag === 2) { this.account(1); return tag === 2; }
        if (tag === 3) { this.account(8); return this.take(8).readBigInt64BE(0); }
        if (tag === 4) {
            this.account(8); const n = this.take(8).readDoubleBE(0);
            if (!Number.isFinite(n)) fail(); return n;
        }
        if (tag === 5) return utf8.decode(this.blob());
        if (tag === 6) return this.blob();
        if (tag === 7 || tag === 8) {
            const n = this.count();
            if (n > NODES - this.nodes || n > this.frame.length - this.pos ||
                (tag === 8 && n > 32)) fail();
            if (tag === 7) {
                const values = [];
                for (let i = 0; i < n; i++) values.push(this.value(depth + 1));
                return values;
            }
            const fields = new Map();
            let prev = null;
            for (let i = 0; i < n; i++) {
                const raw = this.blob(48), key = utf8.decode(raw);
                if (prev !== null && Buffer.compare(prev, raw) >= 0) fail();
                prev = raw; fields.set(key, this.value(depth + 1));
            }
            return fields;
        }
        fail();
    }
}
function decode(frame) {
    const reader = new Reader(frame), value = reader.value();
    if (reader.pos !== frame.length) fail();
    return value;
}
function count(n) { const b = Buffer.alloc(4); b.writeUInt32BE(n); return b; }
function tag(n) { return Buffer.from([n]); }
function blob(b) { return Buffer.concat([count(b.length), b]); }
function text(s) {
    const b = Buffer.from(s, "utf8");
    if (utf8.decode(b) !== s) fail(); // Reject lone UTF-16 surrogates.
    return b;
}
// Only used for bounded decoded frames or the fixed native fixture.
function encodeValue(v) {
    if (v === null) return tag(0);
    if (typeof v === "boolean") return tag(v ? 2 : 1);
    if (typeof v === "bigint") {
        const b = Buffer.alloc(9); b[0] = 3; b.writeBigInt64BE(v,1); return b;
    }
    if (typeof v === "number" && Number.isFinite(v)) {
        const b = Buffer.alloc(9); b[0] = 4; b.writeDoubleBE(v,1); return b;
    }
    if (typeof v === "string") return Buffer.concat([tag(5), blob(text(v))]);
    if (Buffer.isBuffer(v)) return Buffer.concat([tag(6), blob(v)]);
    if (Array.isArray(v)) return Buffer.concat([tag(7), count(v.length), ...v.map(encodeValue)]);
    if (v instanceof Map) {
        const fields = [...v].map(([k,x])=>[text(k),x]).sort((a,b)=>Buffer.compare(a[0],b[0]));
        return Buffer.concat([tag(8),count(fields.length),...fields.flatMap(([k,x])=>[blob(k),encodeValue(x)])]);
    }
    fail();
}
function fixture() {
    return new Map([
        ["binary", Buffer.from([0,255,128])], ["flags",[true,false]],
        ["floats",[-0,1.5,Number.MIN_VALUE]],
        ["integers",[-(2n**63n),2n**63n-1n,2n**53n+1n]],
        ["nested",new Map([["nothing",null],["text","\ufeffcaf\u00e9\u{1f600}\0"]])]
    ]);
}
function readBounded() {
    const b = Buffer.alloc(FRAME+1); let pos = 0;
    while (pos < b.length) {
        const n = fs.readSync(0,b,pos,b.length-pos,null);
        if (!n) break; pos += n;
    }
    return b.subarray(0,pos);
}
try {
    const mode = process.argv[2];
    if (mode !== "fixture" && mode !== "echo" && mode !== "transform") fail();
    let value = mode === "fixture" ? fixture() : decode(readBounded());
    if (mode === "transform") {
        if (!(value instanceof Map) || value.size !== 3 ||
            !Buffer.isBuffer(value.get("binary")) || typeof value.get("integer") !== "bigint" ||
            typeof value.get("text") !== "string") fail();
        value = new Map([
            ["binary", Buffer.from(value.get("binary")).reverse()],
            ["integer", value.get("integer") + 1n],
            ["text", value.get("text") + ":js"]
        ]);
    }
    const output = Buffer.concat([Buffer.from("CV01"),encodeValue(value)]);
    decode(output);
    fs.writeFileSync(1, output);
} catch (_) {
    process.stderr.write("CV01 rejected\n");
    process.exitCode = 2;
}
