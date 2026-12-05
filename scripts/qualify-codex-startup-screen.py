"""Bounded observer for Codex 0.160.0's rendered, unauthenticated choice screen."""

import codecs
import re
import unicodedata


class Screen:
    def __init__(self, width=120, height=40):
        self.width, self.height = width, height
        self.rows = [[" "] * width for _ in range(height)]
        self.row = self.col = 0
        self.saved = (0, 0)
        self.pending = ""
        self.decoder = codecs.getincrementaldecoder("utf-8")("strict")
        self.total = 0
        self.synchronized = False
        self.wrap = True

    @property
    def login_choices(self):
        if self.synchronized or self.pending or self.decoder.getstate()[0]:
            return False
        lines = ["".join(row).strip() for row in self.rows]
        labels = ("Sign in with ChatGPT", "Sign in with Device Code",
                  "Provide your own API key")
        locations = []
        for index, label in enumerate(labels, 1):
            matches = [i for i, line in enumerate(lines)
                       if re.fullmatch(rf">?\s*{index}\. {re.escape(label)}", line)]
            if len(matches) != 1:
                return False
            locations.append(matches[0])
        return locations == sorted(locations)

    def linefeed(self):
        if self.row == self.height - 1:
            self.rows.pop(0)
            self.rows.append([" "] * self.width)
        else:
            self.row += 1

    def put(self, ch):
        if unicodedata.combining(ch):
            return
        width = 2 if unicodedata.east_asian_width(ch) in {"W", "F"} else 1
        if self.col + width > self.width:
            if self.wrap:
                self.col = 0
                self.linefeed()
            else:
                self.col = self.width - width
        self.rows[self.row][self.col] = ch
        if width == 2:
            self.rows[self.row][self.col + 1] = " "
        self.col += width

    def csi(self, args, op):
        if args.startswith("?"):
            if op in {"h", "l"}:
                for mode in args[1:].split(";"):
                    if mode == "1049":
                        self.rows = [[" "] * self.width for _ in range(self.height)]
                        self.row = self.col = 0
                    elif mode == "2026":
                        self.synchronized = op == "h"
                    elif mode == "7":
                        self.wrap = op == "h"
                    elif mode not in {"1", "12", "25", "1000", "1002", "1003",
                                      "1004", "1005", "1006", "2004"}:
                        raise ValueError("unsupported terminal mode")
                return b""
            if args == "?" and op == "u":
                return b"\x1b[?0u"
            if args == "?6" and op == "n":
                return f"\x1b[?{self.row+1};{min(self.col+1,self.width)}R".encode()
            raise ValueError("unsupported private terminal command")
        if op == "m" and re.fullmatch(r"[0-9;:]*", args):
            return b""
        if op == "q" and re.fullmatch(r"[0-9]* ", args):
            return b""
        if op == "u" and re.fullmatch(r"[><=][0-9;]*", args):
            return b""
        if op == "c" and args in {"", "0", ">"}:
            return b"\x1b[?1;2c" if args != ">" else b"\x1b[>0;0;0c"
        if not re.fullmatch(r"[0-9;]*", args) or len(args) > 30:
            raise ValueError("unsupported terminal command")
        nums = [int(n or "0") for n in args.split(";")]
        n = nums[0] or 1
        if op in "Hf":
            if len(nums) > 2:
                raise ValueError("invalid cursor position")
            self.row = max(0, min(self.height - 1, n - 1))
            self.col = max(0, min(self.width - 1, ((nums[1] or 1) if len(nums)==2 else 1)-1))
        elif op in "ABEF":
            self.row = max(0, min(self.height - 1, self.row + (n if op in "BE" else -n)))
            if op in "EF":
                self.col = 0
        elif op in "CD":
            self.col = max(0, min(self.width - 1, self.col + (n if op == "C" else -n)))
        elif op == "G":
            self.col = min(self.width - 1, n - 1)
        elif op == "d":
            self.row = min(self.height - 1, n - 1)
        elif op == "J":
            if nums[0] in {2, 3}:
                self.rows = [[" "] * self.width for _ in range(self.height)]
            elif nums[0] == 0:
                self.rows[self.row][self.col:] = [" "] * max(0, self.width - self.col)
                for row in range(self.row + 1, self.height):
                    self.rows[row] = [" "] * self.width
            elif nums[0] == 1:
                for row in range(self.row):
                    self.rows[row] = [" "] * self.width
                end = min(self.width, self.col + 1)
                self.rows[self.row][:end] = [" "] * end
            else:
                raise ValueError("unsupported erase mode")
        elif op == "K":
            start = self.col if nums[0] == 0 else 0
            end = min(self.col + 1, self.width) if nums[0] == 1 else self.width
            if nums[0] not in {0, 1, 2}:
                raise ValueError("unsupported erase mode")
            self.rows[self.row][start:end] = [" "] * (end-start)
        elif op == "X":
            end = min(self.width, self.col+n)
            self.rows[self.row][self.col:end] = [" "] * (end-self.col)
        elif op in "ST":
            for _ in range(min(n, self.height)):
                if op == "S":
                    self.rows.pop(0)
                    self.rows.append([" "] * self.width)
                else:
                    self.rows.pop()
                    self.rows.insert(0, [" "] * self.width)
        elif op == "s" and not args:
            self.saved = self.row, self.col
        elif op == "u" and not args:
            self.row, self.col = self.saved
        elif op == "n" and args == "6":
            return f"\x1b[{self.row+1};{min(self.col+1,self.width)}R".encode()
        elif op == "t" and args == "18":
            return f"\x1b[8;{self.height};{self.width}t".encode()
        else:
            raise ValueError("unsupported terminal command")
        return b""

    def feed(self, data):
        self.total += len(data)
        if self.total > 512 * 1024:
            raise ValueError("terminal output limit")
        try:
            self.pending += self.decoder.decode(data)
        except UnicodeError:
            raise ValueError("terminal encoding") from None
        replies = bytearray()
        s = self.pending
        pos = 0
        while pos < len(s):
            ch = s[pos]
            if ch == "\x1b":
                if pos + 1 == len(s):
                    break
                kind = s[pos+1]
                if kind == "[":
                    match = re.match(r"\x1b\[([0-?]*[ -/]*)([@-~])", s[pos:])
                    if not match:
                        if len(s)-pos > 80:
                            raise ValueError("invalid terminal escape")
                        break
                    replies.extend(self.csi(*match.groups()))
                    pos += len(match[0])
                    continue
                if kind in "]P":
                    match = re.search(r"\x07|\x1b\\", s[pos+2:])
                    if not match:
                        if len(s)-pos > 4096:
                            raise ValueError("terminal string limit")
                        break
                    if kind == "P":
                        raise ValueError("unsupported terminal string")
                    # Only title and color queries have no effect on screen cells.
                    content = s[pos+2:pos+2+match.start()]
                    if not re.match(r"^(?:0|1|2|10|11);", content):
                        raise ValueError("unsupported terminal string")
                    if content in {"10;?", "11;?"}:
                        color = "ffff/ffff/ffff" if content[0:2]=="10" else "0000/0000/0000"
                        replies.extend(f"\x1b]{content[:2]};rgb:{color}\x1b\\".encode())
                    pos += 2 + match.end()
                    continue
                if kind == "7":
                    self.saved = self.row, self.col
                elif kind == "8":
                    self.row, self.col = self.saved
                elif kind == "D":
                    self.linefeed()
                elif kind == "E":
                    self.col = 0
                    self.linefeed()
                elif kind == "M":
                    if self.row:
                        self.row -= 1
                    else:
                        self.rows.pop()
                        self.rows.insert(0, [" "] * self.width)
                elif kind not in "=>":
                    raise ValueError("unsupported terminal escape")
                pos += 2
                continue
            if ch == "\r":
                self.col = 0
            elif ch == "\n":
                self.linefeed()
            elif ch == "\b":
                self.col = max(0, self.col-1)
            elif ch == "\t":
                self.col = min(self.width, ((self.col // 8) + 1) * 8)
            elif ch in "\x07\x00":
                pass
            elif ch.isprintable():
                self.put(ch)
            else:
                raise ValueError("unsupported terminal control")
            pos += 1
        self.pending = s[pos:]
        return bytes(replies)
