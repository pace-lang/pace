import 'dart:io';

String extractField(String line, String key) {
  final idx = line.indexOf(key);
  if (idx < 0) return '';
  final start = idx + key.length;
  final end = line.indexOf(' ', start);
  return end < 0 ? line.substring(start) : line.substring(start, end);
}

void main() {
  final raw = File('data.log').readAsStringSync();
  final lines = raw.split('\n');
  var errorCount = 0;
  var maxLatency = 0;
  final svcCounts = <String, int>{};
  for (final line in lines) {
    if (!line.contains('LEVEL=ERROR')) continue;
    errorCount++;
    final svc = extractField(line, 'service=');
    svcCounts[svc] = (svcCounts[svc] ?? 0) + 1;
    final lat = int.tryParse(extractField(line, 'latency_ms=')) ?? 0;
    if (lat > maxLatency) maxLatency = lat;
  }
  print('errors=$errorCount services=${svcCounts.length} max_latency=$maxLatency');
}
