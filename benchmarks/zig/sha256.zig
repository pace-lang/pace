const std = @import("std");

fn printU64(v: u64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

fn rotr(x: u32, n: u5) u32 {
    return std.math.rotr(u32, x, n);
}

fn digest(message: []const u8, k: *const [64]u32, h: *[8]u32) void {
    var w: [64]u32 = undefined;
    var at: usize = 0;
    while (at + 64 <= message.len) : (at += 64) {
        for (0..16) |t| {
            const p = at + t * 4;
            w[t] = (@as(u32, message[p]) << 24) |
                (@as(u32, message[p + 1]) << 16) |
                (@as(u32, message[p + 2]) << 8) |
                @as(u32, message[p + 3]);
        }
        for (16..64) |t| {
            const x = w[t - 15];
            const y = w[t - 2];
            const s0 = rotr(x, 7) ^ rotr(x, 18) ^ (x >> 3);
            const s1 = rotr(y, 17) ^ rotr(y, 19) ^ (y >> 10);
            w[t] = w[t - 16] +% s0 +% w[t - 7] +% s1;
        }
        var a = h[0];
        var b = h[1];
        var c = h[2];
        var d = h[3];
        var e = h[4];
        var f = h[5];
        var g = h[6];
        var l = h[7];
        for (0..64) |t| {
            const s1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
            const ch = (e & f) ^ (~e & g);
            const t1 = l +% s1 +% ch +% k[t] +% w[t];
            const s0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
            const t2 = s0 +% ((a & b) ^ (a & c) ^ (b & c));
            l = g;
            g = f;
            f = e;
            e = d +% t1;
            d = c;
            c = b;
            b = a;
            a = t1 +% t2;
        }
        h[0] +%= a;
        h[1] +%= b;
        h[2] +%= c;
        h[3] +%= d;
        h[4] +%= e;
        h[5] +%= f;
        h[6] +%= g;
        h[7] +%= l;
    }
}

pub fn main() !void {
    const alloc = std.heap.page_allocator;
    const n: usize = 33_554_432;
    const message = try alloc.alloc(u8, n);
    defer alloc.free(message);
    @memset(message, 0);
    var i: usize = 0;
    while (i < n) : (i += 4099) message[i] = 97;
    const k = [64]u32{
        1116352408, 1899447441, 3049323471, 3921009573, 961987163, 1508970993, 2453635748, 2870763221,
        3624381080, 310598401, 607225278, 1426881987, 1925078388, 2162078206, 2614888103, 3248222580,
        3835390401, 4022224774, 264347078, 604807628, 770255983, 1249150122, 1555081692, 1996064986,
        2554220882, 2821834349, 2952996808, 3210313671, 3336571891, 3584528711, 113926993, 338241895,
        666307205, 773529912, 1294757372, 1396182291, 1695183700, 1986661051, 2177026350, 2456956037,
        2730485921, 2820302411, 3259730800, 3345764771, 3516065817, 3600352804, 4094571909, 275423344,
        430227734, 506948616, 659060556, 883997877, 958139571, 1322822218, 1537002063, 1747873779,
        1955562222, 2024104815, 2227730452, 2361852424, 2428436474, 2756734187, 3204031479, 3329325298,
    };
    var h = [8]u32{
        1779033703, 3144134277, 1013904242, 2773480762, 1359893119, 2600822924, 528734635, 1541459225,
    };
    digest(message, &k, &h);
    printU64(@as(u64, h[0]) * 1000003 + @as(u64, h[7]));
}
