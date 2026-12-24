"""Minimal zero-dependency RFC 8259 JSON parser and serializer for `clic` Mojo bindings."""

from std.collections import List


def json_encode_float64(v: Float64) -> String:
    """Encodes a `Float64` for `clic-ffi` JSON (`"NaN"`, `"Infinity"`, `"-Infinity"`, or finite number)."""
    if v != v:
        return '"NaN"'
    var pos_inf = Float64(1.0) / Float64(0.0)
    if v == pos_inf:
        return '"Infinity"'
    if v == -pos_inf:
        return '"-Infinity"'
    return String(v)


struct _JsonNode(Copyable, Defaultable, Deinitable):
    """Flat arena node inside [`JsonDoc`]; avoids recursive struct definitions.
    """

    var kind: Int  # 0=null, 1=bool, 2=int128, 3=float, 4=string, 5=array, 6=object, 7=uint128
    var bool_val: Bool
    var int_val: Int128
    var uint_val: UInt128
    var float_val: Float64
    var str_val: String
    var children: List[Int]
    var obj_keys: List[String]

    def __init__(out self):
        self.kind = 0
        self.bool_val = False
        self.int_val = 0
        self.uint_val = 0
        self.float_val = 0.0
        self.str_val = String()
        self.children = List[Int]()
        self.obj_keys = List[String]()


struct JsonDoc(Copyable, Defaultable, Deinitable):
    """Arena-allocated JSON document parsed from `libclic_ffi` responses."""

    var nodes: List[_JsonNode]
    var root: Int

    def __init__(out self):
        self.nodes = List[_JsonNode]()
        self.root = -1

    def _push(mut self, var node: _JsonNode) -> Int:
        var idx = len(self.nodes)
        self.nodes.append(node^)
        return idx

    def is_null(self, idx: Int) -> Bool:
        return self.nodes[idx].kind == 0

    def is_string(self, idx: Int) -> Bool:
        return self.nodes[idx].kind == 4

    def is_object(self, idx: Int) -> Bool:
        return self.nodes[idx].kind == 6

    def as_bool(self, idx: Int) raises -> Bool:
        if self.nodes[idx].kind != 1:
            raise Error("expected JSON bool")
        return self.nodes[idx].bool_val

    def as_int128(self, idx: Int) raises -> Int128:
        if self.nodes[idx].kind == 2:
            return self.nodes[idx].int_val
        raise Error("expected signed 128-bit JSON int")

    def as_uint128(self, idx: Int) raises -> UInt128:
        if self.nodes[idx].kind == 7:
            return self.nodes[idx].uint_val
        if self.nodes[idx].kind == 2 and self.nodes[idx].int_val >= 0:
            return UInt128(self.nodes[idx].int_val)
        raise Error("expected unsigned 128-bit JSON int")

    def as_int(self, idx: Int) raises -> Int64:
        if self.nodes[idx].kind == 2:
            var v = self.nodes[idx].int_val
            if v >= Int128(Int64.MIN) and v <= Int128(Int64.MAX):
                return Int64(v)
            raise Error("JSON integer out of range for Int64")
        raise Error("expected JSON int")

    def as_uint(self, idx: Int) raises -> UInt64:
        if self.nodes[idx].kind == 7:
            var v = self.nodes[idx].uint_val
            if v <= UInt128(UInt64.MAX):
                return UInt64(v)
            raise Error("JSON integer out of range for UInt64")
        if self.nodes[idx].kind == 2 and self.nodes[idx].int_val >= 0:
            var v = UInt128(self.nodes[idx].int_val)
            if v <= UInt128(UInt64.MAX):
                return UInt64(v)
            raise Error("JSON integer out of range for UInt64")
        raise Error("expected unsigned JSON int")

    def as_float(self, idx: Int) raises -> Float64:
        if self.nodes[idx].kind == 3:
            return self.nodes[idx].float_val
        if self.nodes[idx].kind == 2:
            return Float64(self.nodes[idx].int_val)
        if self.nodes[idx].kind == 7:
            return Float64(self.nodes[idx].uint_val)
        if self.nodes[idx].kind == 4:
            if self.nodes[idx].str_val == "NaN":
                return Float64(0.0) / Float64(0.0)
            if self.nodes[idx].str_val == "Infinity":
                return Float64(1.0) / Float64(0.0)
            if self.nodes[idx].str_val == "-Infinity":
                return Float64(-1.0) / Float64(0.0)
        raise Error("expected JSON float")

    def as_string(self, idx: Int) raises -> String:
        if self.nodes[idx].kind != 4:
            raise Error("expected JSON string")
        return self.nodes[idx].str_val

    def arr_len(self, idx: Int) raises -> Int:
        if self.nodes[idx].kind != 5:
            raise Error("expected JSON array")
        return len(self.nodes[idx].children)

    def arr_at(self, idx: Int, i: Int) -> Int:
        return self.nodes[idx].children[i]

    def obj_len(self, idx: Int) raises -> Int:
        if self.nodes[idx].kind != 6:
            raise Error("expected JSON object")
        return len(self.nodes[idx].obj_keys)

    def obj_key(self, idx: Int, i: Int) -> String:
        return self.nodes[idx].obj_keys[i]

    def obj_val(self, idx: Int, i: Int) -> Int:
        return self.nodes[idx].children[i]

    def has_key(self, idx: Int, key: String) -> Bool:
        if self.nodes[idx].kind != 6:
            return False
        ref keys = self.nodes[idx].obj_keys
        for i in range(len(keys)):
            if keys[i] == key:
                return True
        return False

    def get(self, idx: Int, key: String) raises -> Int:
        if self.nodes[idx].kind != 6:
            raise Error("expected JSON object when looking up `" + key + "`")
        ref keys = self.nodes[idx].obj_keys
        for i in range(len(keys)):
            if keys[i] == key:
                return self.nodes[idx].children[i]
        raise Error("missing JSON key `" + key + "`")

    def to_json(self, idx: Int) -> String:
        ref node = self.nodes[idx]
        if node.kind == 0:
            return "null"
        if node.kind == 1:
            return "true" if node.bool_val else "false"
        if node.kind == 2:
            return String(node.int_val)
        if node.kind == 7:
            return String(node.uint_val)
        if node.kind == 3:
            return json_encode_float64(node.float_val)
        if node.kind == 4:
            return json_quote(node.str_val)
        if node.kind == 5:
            var out = String("[")
            for i in range(len(node.children)):
                if i > 0:
                    out += ","
                out += self.to_json(node.children[i])
            return out + "]"
        var out = String("{")
        for i in range(len(node.obj_keys)):
            if i > 0:
                out += ","
            out += json_quote(node.obj_keys[i]) + ":" + self.to_json(
                node.children[i]
            )
        return out + "}"


def json_quote(text: String) -> String:
    """Encodes `text` as a double-quoted RFC 8259 JSON string."""
    var out = List[UInt8]()
    out.append(UInt8(ord('"')))
    var bytes = text.as_bytes()
    var hex = String("0123456789abcdef")
    var hb = hex.as_bytes()
    for i in range(len(bytes)):
        var b = Int(bytes[i])
        if b == ord('"'):
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord('"')))
        elif b == ord("\\"):
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord("\\")))
        elif b == 0x08:
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord("b")))
        elif b == 0x0C:
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord("f")))
        elif b == ord("\n"):
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord("n")))
        elif b == ord("\r"):
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord("r")))
        elif b == ord("\t"):
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord("t")))
        elif b < 0x20:
            out.append(UInt8(ord("\\")))
            out.append(UInt8(ord("u")))
            out.append(UInt8(ord("0")))
            out.append(UInt8(ord("0")))
            out.append(hb[b >> 4])
            out.append(hb[b & 0x0F])
        else:
            out.append(bytes[i])
    out.append(UInt8(ord('"')))
    return String(unsafe_from_utf8=Span(out))


struct _JsonParser:
    var src: String
    var pos: Int
    var doc: JsonDoc

    def __init__(out self, src: String):
        self.src = src
        self.pos = 0
        self.doc = JsonDoc()

    def _len(self) -> Int:
        return len(self.src.as_bytes())

    def _peek(self) -> Int:
        var b = self.src.as_bytes()
        if self.pos >= len(b):
            return -1
        return Int(b[self.pos])

    def _skip_ws(mut self):
        var b = self.src.as_bytes()
        var n = len(b)
        while self.pos < n:
            var c = Int(b[self.pos])
            if c == 32 or c == 9 or c == 10 or c == 13:
                self.pos += 1
            else:
                break

    def parse_value(mut self) raises -> Int:
        self._skip_ws()
        var c = self._peek()
        if c == -1:
            raise Error("unexpected end of JSON")
        if c == ord("{"):
            return self._parse_object()
        if c == ord("["):
            return self._parse_array()
        if c == ord('"'):
            var n = _JsonNode()
            n.kind = 4
            n.str_val = self._parse_string()
            return self.doc._push(n^)
        if c == ord("t"):
            self._expect_literal("true")
            var n = _JsonNode()
            n.kind = 1
            n.bool_val = True
            return self.doc._push(n^)
        if c == ord("f"):
            self._expect_literal("false")
            var n = _JsonNode()
            n.kind = 1
            n.bool_val = False
            return self.doc._push(n^)
        if c == ord("n"):
            self._expect_literal("null")
            return self.doc._push(_JsonNode())
        if c == ord("-") or (c >= ord("0") and c <= ord("9")):
            return self._parse_number()
        raise Error(
            "unexpected character in JSON at offset " + String(self.pos)
        )

    def _expect_literal(mut self, lit: String) raises:
        var lb = lit.as_bytes()
        var sb = self.src.as_bytes()
        if self.pos + len(lb) > len(sb):
            raise Error("unexpected end of JSON while expecting " + lit)
        for i in range(len(lb)):
            if sb[self.pos + i] != lb[i]:
                raise Error("expected `" + lit + "` in JSON")
        self.pos += len(lb)

    def _parse_string(mut self) raises -> String:
        var n = self._len()
        if self.pos >= n or Int(self.src.as_bytes()[self.pos]) != ord('"'):
            raise Error('expected `"` in JSON string')
        self.pos += 1
        var out_bytes = List[UInt8]()
        while self.pos < n:
            var c = Int(self.src.as_bytes()[self.pos])
            self.pos += 1
            if c == ord('"'):
                return String(unsafe_from_utf8=Span(out_bytes))
            if c == ord("\\"):
                if self.pos >= n:
                    raise Error("unterminated JSON escape")
                var esc = Int(self.src.as_bytes()[self.pos])
                self.pos += 1
                if esc == ord('"'):
                    out_bytes.append(UInt8(ord('"')))
                elif esc == ord("\\"):
                    out_bytes.append(UInt8(ord("\\")))
                elif esc == ord("/"):
                    out_bytes.append(UInt8(ord("/")))
                elif esc == ord("b"):
                    out_bytes.append(UInt8(0x08))
                elif esc == ord("f"):
                    out_bytes.append(UInt8(0x0C))
                elif esc == ord("n"):
                    out_bytes.append(UInt8(ord("\n")))
                elif esc == ord("r"):
                    out_bytes.append(UInt8(ord("\r")))
                elif esc == ord("t"):
                    out_bytes.append(UInt8(ord("\t")))
                elif esc == ord("u"):
                    var code = self._parse_hex4()
                    if code >= 0xD800 and code <= 0xDBFF:
                        if (
                            self.pos + 2 > n
                            or Int(self.src.as_bytes()[self.pos]) != ord("\\")
                            or Int(self.src.as_bytes()[self.pos + 1])
                            != ord("u")
                        ):
                            raise Error("unpaired UTF-16 high surrogate in JSON")
                        self.pos += 2
                        var low = self._parse_hex4()
                        if low < 0xDC00 or low > 0xDFFF:
                            raise Error("invalid UTF-16 low surrogate in JSON")
                        code = (
                            0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00)
                        )
                    elif code >= 0xDC00 and code <= 0xDFFF:
                        raise Error("unpaired UTF-16 low surrogate in JSON")
                    _append_utf8(out_bytes, code)
                else:
                    raise Error("invalid JSON escape")
            else:
                out_bytes.append(UInt8(c))
        raise Error("unterminated JSON string")

    def _parse_hex4(mut self) raises -> Int:
        var b = self.src.as_bytes()
        if self.pos + 4 > len(b):
            raise Error("incomplete \\uXXXX escape")
        var val = 0
        for i in range(4):
            var ch = Int(b[self.pos + i])
            val <<= 4
            if ch >= ord("0") and ch <= ord("9"):
                val |= ch - ord("0")
            elif ch >= ord("a") and ch <= ord("f"):
                val |= ch - ord("a") + 10
            elif ch >= ord("A") and ch <= ord("F"):
                val |= ch - ord("A") + 10
            else:
                raise Error("invalid hex digit in \\uXXXX escape")
        self.pos += 4
        return val

    def _parse_number(mut self) raises -> Int:
        var b = self.src.as_bytes()
        var n = len(b)
        var start = self.pos
        var is_float = False
        var is_neg = False
        if self.pos < n and Int(b[self.pos]) == ord("-"):
            is_neg = True
            self.pos += 1
        var digit_start = self.pos
        while self.pos < n:
            var c = Int(b[self.pos])
            if c >= ord("0") and c <= ord("9"):
                self.pos += 1
            elif c == ord(".") or c == ord("e") or c == ord("E"):
                is_float = True
                self.pos += 1
                if (c == ord("e") or c == ord("E")) and self.pos < n:
                    var sign = Int(b[self.pos])
                    if sign == ord("+") or sign == ord("-"):
                        self.pos += 1
            else:
                break
        if self.pos == digit_start:
            raise Error("invalid JSON number at offset " + String(start))
        var raw = String(self.src[byte = start : self.pos])
        var node = _JsonNode()
        if is_float:
            node.kind = 3
            node.float_val = atof(raw)
        else:
            var acc: UInt128 = 0
            var overflow = False
            comptime MAX_DIV10: UInt128 = 34028236692093846346337460743176821145
            comptime MAX_REM: UInt128 = 5
            for j in range(digit_start, self.pos):
                var d = UInt128(Int(b[j]) - ord("0"))
                if acc > MAX_DIV10 or (acc == MAX_DIV10 and d > MAX_REM):
                    overflow = True
                    break
                acc = acc * 10 + d
            comptime I128_MIN_MAG: UInt128 = 170141183460469231731687303715884105728
            comptime I128_MAX_MAG: UInt128 = 170141183460469231731687303715884105727
            if is_neg:
                if overflow or acc > I128_MIN_MAG:
                    node.kind = 3
                    node.float_val = atof(raw)
                elif acc == I128_MIN_MAG:
                    node.kind = 2
                    node.int_val = Int128.MIN
                else:
                    node.kind = 2
                    node.int_val = -Int128(acc)
            else:
                if overflow:
                    node.kind = 3
                    node.float_val = atof(raw)
                elif acc <= I128_MAX_MAG:
                    node.kind = 2
                    node.int_val = Int128(acc)
                    node.uint_val = acc
                else:
                    node.kind = 7
                    node.uint_val = acc
        return self.doc._push(node^)

    def _parse_array(mut self) raises -> Int:
        self.pos += 1  # '['
        var children = List[Int]()
        self._skip_ws()
        if self._peek() == ord("]"):
            self.pos += 1
            var node = _JsonNode()
            node.kind = 5
            node.children = children^
            return self.doc._push(node^)
        while True:
            children.append(self.parse_value())
            self._skip_ws()
            var c = self._peek()
            if c == ord(","):
                self.pos += 1
            elif c == ord("]"):
                self.pos += 1
                var node = _JsonNode()
                node.kind = 5
                node.children = children^
                return self.doc._push(node^)
            else:
                raise Error("expected `,` or `]` in JSON array")

    def _parse_object(mut self) raises -> Int:
        self.pos += 1  # '{'
        var keys = List[String]()
        var children = List[Int]()
        self._skip_ws()
        if self._peek() == ord("}"):
            self.pos += 1
            var node = _JsonNode()
            node.kind = 6
            node.obj_keys = keys^
            node.children = children^
            return self.doc._push(node^)
        while True:
            self._skip_ws()
            var key = self._parse_string()
            self._skip_ws()
            if self._peek() != ord(":"):
                raise Error("expected `:` in JSON object")
            self.pos += 1
            var val_idx = self.parse_value()
            keys.append(key^)
            children.append(val_idx)
            self._skip_ws()
            var c = self._peek()
            if c == ord(","):
                self.pos += 1
            elif c == ord("}"):
                self.pos += 1
                var node = _JsonNode()
                node.kind = 6
                node.obj_keys = keys^
                node.children = children^
                return self.doc._push(node^)
            else:
                raise Error("expected `,` or `}` in JSON object")

    def into_doc(deinit self) -> JsonDoc:
        return self.doc^


def _append_utf8(mut out: List[UInt8], code: Int):
    if code < 0x80:
        out.append(UInt8(code))
    elif code < 0x800:
        out.append(UInt8(0xC0 | (code >> 6)))
        out.append(UInt8(0x80 | (code & 0x3F)))
    elif code < 0x10000:
        out.append(UInt8(0xE0 | (code >> 12)))
        out.append(UInt8(0x80 | ((code >> 6) & 0x3F)))
        out.append(UInt8(0x80 | (code & 0x3F)))
    else:
        out.append(UInt8(0xF0 | (code >> 18)))
        out.append(UInt8(0x80 | ((code >> 12) & 0x3F)))
        out.append(UInt8(0x80 | ((code >> 6) & 0x3F)))
        out.append(UInt8(0x80 | (code & 0x3F)))


def parse_json(text: String) raises -> JsonDoc:
    """Parses a complete RFC 8259 JSON document into a [`JsonDoc`]."""
    var p = _JsonParser(text)
    p.doc.root = p.parse_value()
    p._skip_ws()
    if p.pos != p._len():
        raise Error("unexpected trailing characters in JSON")
    return p^.into_doc()
