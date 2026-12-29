const std = @import("std");

fn printI64(v: i64) void {
    var buf: [64]u8 = undefined;
    const s = std.fmt.bufPrint(&buf, "{d}\n", .{v}) catch return;
    _ = std.os.linux.write(1, s.ptr, s.len);
}

const Node = struct {
    left: ?*Node,
    right: ?*Node,
};

fn makeTree(alloc: std.mem.Allocator, depth: i64) !?*Node {
    if (depth <= 0) return null;
    const node = try alloc.create(Node);
    node.left = try makeTree(alloc, depth - 1);
    node.right = try makeTree(alloc, depth - 1);
    return node;
}

fn checkTree(tree: ?*const Node) i64 {
    const node = tree orelse return 1;
    return 1 + checkTree(node.left) + checkTree(node.right);
}

pub fn main() !void {
    const page = std.heap.page_allocator;
    var top_arena = std.heap.ArenaAllocator.init(page);
    defer top_arena.deinit();
    const least: i64 = 4;
    const most: i64 = 18;
    var total = checkTree(try makeTree(top_arena.allocator(), most + 1));
    _ = top_arena.reset(.retain_capacity);

    var kept_arena = std.heap.ArenaAllocator.init(page);
    defer kept_arena.deinit();
    const kept = try makeTree(kept_arena.allocator(), most);

    var work_arena = std.heap.ArenaAllocator.init(page);
    defer work_arena.deinit();

    var depth = least;
    while (depth <= most) : (depth += 2) {
        const rounds = @as(i64, 1) << @intCast(most - depth + least);
        var r: i64 = 0;
        while (r < rounds) : (r += 1) {
            const t = try makeTree(work_arena.allocator(), depth);
            total += checkTree(t);
            _ = work_arena.reset(.retain_capacity);
        }
    }
    total += checkTree(kept);
    printI64(total);
}
