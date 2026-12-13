const std = @import("std");
fn fib(n: i64) i64 {
    if (n <= 1) return n;
    return fib(n - 1) + fib(n - 2);
}
pub fn main() !void {
    var buf: [64]u8 = undefined;
    const s = try std.fmt.bufPrint(&buf, "{d}\n", .{fib(35)});
    _ = try std.posix.write(std.posix.STDOUT_FILENO, s);
}
