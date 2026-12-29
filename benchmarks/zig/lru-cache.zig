const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

const MAP_CAP: usize = 32768;
const MAP_MASK: usize = MAP_CAP - 1;

fn mapHash(key: i64) usize {
    var h = (key ^ (key >> 16)) *% 1140071481;
    if (h < 0) h = 0 -% h;
    return @as(usize, @intCast(h)) & MAP_MASK;
}

fn mapPut(keys: []i64, vals: []usize, states: []u8, key: i64, val: usize) void {
    var idx = mapHash(key);
    var first_tomb: usize = MAP_CAP;
    for (0..MAP_CAP) |_| {
        const st = states[idx];
        if (st == 0) {
            if (first_tomb < MAP_CAP) idx = first_tomb;
            keys[idx] = key;
            vals[idx] = val;
            states[idx] = 1;
            return;
        } else if (st == 2) {
            if (first_tomb == MAP_CAP) first_tomb = idx;
        } else if (keys[idx] == key) {
            vals[idx] = val;
            return;
        }
        idx = (idx + 1) & MAP_MASK;
    }
    if (first_tomb < MAP_CAP) {
        keys[first_tomb] = key;
        vals[first_tomb] = val;
        states[first_tomb] = 1;
    }
}

fn mapGet(keys: []const i64, vals: []const usize, states: []const u8, key: i64) usize {
    var idx = mapHash(key);
    for (0..MAP_CAP) |_| {
        const st = states[idx];
        if (st == 0) return 0;
        if (st == 1 and keys[idx] == key) return vals[idx];
        idx = (idx + 1) & MAP_MASK;
    }
    return 0;
}

fn mapRemove(keys: []const i64, states: []u8, key: i64) void {
    var idx = mapHash(key);
    for (0..MAP_CAP) |_| {
        const st = states[idx];
        if (st == 0) return;
        if (st == 1 and keys[idx] == key) {
            states[idx] = 2;
            return;
        }
        idx = (idx + 1) & MAP_MASK;
    }
}

fn unlinkNode(next: []usize, before: []usize, at: usize) void {
    const a = before[at];
    const b = next[at];
    next[a] = b;
    before[b] = a;
}

fn moveFirst(next: []usize, before: []usize, at: usize) void {
    const b = next[0];
    next[0] = at;
    before[at] = 0;
    next[at] = b;
    before[b] = at;
}

pub fn main() void {
    const room: usize = 10000;
    var next = std.mem.zeroes([10001]usize);
    var before = std.mem.zeroes([10001]usize);
    var keys = std.mem.zeroes([10001]i64);
    var values = std.mem.zeroes([10001]i64);
    var m_keys = std.mem.zeroes([MAP_CAP]i64);
    var m_vals = std.mem.zeroes([MAP_CAP]usize);
    var m_states = std.mem.zeroes([MAP_CAP]u8);
    var used: usize = 0;
    var hits: i64 = 0;
    var sum: i64 = 0;
    var state: i64 = 42;
    var i: i64 = 0;
    while (i < 5_000_000) : (i += 1) {
        state = (state *% 1103515245 +% 12345) & 2147483647;
        const key = @rem(state >> 8, 15000);
        const found = mapGet(&m_keys, &m_vals, &m_states, key);
        if (found != 0) {
            hits += 1;
            sum += values[found];
            unlinkNode(&next, &before, found);
            moveFirst(&next, &before, found);
        } else {
            var at = used + 1;
            if (used < room) {
                used += 1;
            } else {
                at = before[0];
                unlinkNode(&next, &before, at);
                mapRemove(&m_keys, &m_states, keys[at]);
            }
            keys[at] = key;
            values[at] = i & 1023;
            mapPut(&m_keys, &m_vals, &m_states, key, at);
            moveFirst(&next, &before, at);
        }
    }
    printI64(hits * 1000003 + sum);
}
