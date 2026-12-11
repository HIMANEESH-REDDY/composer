import ctypes as c
import json
import math
import struct

LIMIT, ITEMS, TEXT = 1048576, 4096, 65536
class Wire:
    def __init__(self, data=b""):
        self.data = bytearray(data)
        self.pos = self.nodes = 0
    def node(self):
        self.nodes += 1
        if self.nodes > ITEMS:
            raise ValueError("node limit")
    def add(self, data):
        if len(data) > LIMIT-len(self.data):
            raise ValueError("byte limit")
        self.data.extend(data)
    def take(self, n):
        if n > len(self.data)-self.pos:
            raise ValueError("truncated wire")
        start=self.pos
        self.pos += n
        return self.data[start:self.pos]
    def pack(self, fmt, value):
        self.add(struct.pack("<"+fmt,value))
    def unpack(self, fmt):
        return struct.unpack("<"+fmt,self.take(struct.calcsize("<"+fmt)))[0]

def encode(w, schema, value):
    w.node()
    kind=schema["kind"]
    if kind=="i64":
        if type(value) is not int or not -(1<<63)<=value<(1<<63):
            raise ValueError("i64 required")
        w.pack("q",value)
    elif kind=="f64":
        if type(value) not in (int,float) or (type(value) is int and abs(value)>2**53) or not math.isfinite(value):
            raise ValueError("finite f64 required")
        w.pack("d",value)
    elif kind=="boolean":
        if type(value) is not bool:
            raise ValueError("boolean required")
        w.pack("B",int(value))
    elif kind=="text":
        if type(value) is not str or len(value)>TEXT:
            raise ValueError("text required")
        data=value.encode("utf-8","strict")
        if len(data)>TEXT:
            raise ValueError("text too long")
        w.pack("I",len(data));w.add(data)
    elif kind=="array":
        if type(value) is not list or len(value)>ITEMS-w.nodes:
            raise ValueError("invalid array")
        w.pack("I",len(value))
        for x in value:
            encode(w,schema["items"],x)
    elif kind=="record":
        fields=schema["fields"]
        if type(value) is not dict or set(value)!={f["name"] for f in fields}:
            raise ValueError("invalid record")
        for f in fields:
            encode(w,f["schema"],value[f["name"]])
    else:
        raise ValueError("invalid schema")

def decode(w,schema):
    w.node()
    kind=schema["kind"]
    if kind=="i64":
        return w.unpack("q")
    if kind=="f64":
        x=w.unpack("d")
        if not math.isfinite(x):
            raise ValueError("nonfinite result")
        return x
    if kind=="boolean":
        x=w.unpack("B")
        if x>1:
            raise ValueError("invalid boolean")
        return bool(x)
    if kind=="text":
        n=w.unpack("I")
        if n>TEXT:
            raise ValueError("text limit")
        return w.take(n).decode("utf-8","strict")
    if kind=="array":
        n=w.unpack("I")
        if n>ITEMS-w.nodes:
            raise ValueError("array limit")
        return [decode(w,schema["items"]) for _ in range(n)]
    if kind=="record":
        return {f["name"]:decode(w,f["schema"]) for f in schema["fields"]}
    raise ValueError("invalid schema")

def invoke(library,*args):
    if len(args)!=len(PARAMETERS):
        raise ValueError("wrong arity")
    w=Wire()
    for schema,value in zip(PARAMETERS,args):
        encode(w,schema,value)
    inp=(c.c_uint8*len(w.data)).from_buffer_copy(w.data)
    out=(c.c_uint8*LIMIT)()
    count=c.c_uint32()
    fn=library.composer_invoke
    fn.argtypes=[c.POINTER(c.c_uint8),c.c_uint32,c.POINTER(c.c_uint8),c.c_uint32,c.POINTER(c.c_uint32)]
    fn.restype=c.c_int32
    status=fn(inp,len(w.data),out,LIMIT,c.byref(count))
    if status or count.value>LIMIT:
        raise RuntimeError("native status "+str(status))
    r=Wire(bytes(out[:count.value]))
    value=decode(r,RESULT)
    if r.pos!=len(r.data):
        raise ValueError("trailing wire bytes")
    return value
