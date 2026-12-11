import 'dart:convert';
import 'dart:io';

void main() {
  final raw = File('data_1mb.json').readAsStringSync();
  final items = jsonDecode(raw) as List<dynamic>;
  var matched = 0;
  final langCounts = <String, int>{};
  for (final item in items) {
    if (item is! Map<String, dynamic>) continue;
    final verNum = item['version'] as num?;
    final ver = verNum?.toDouble() ?? 0.0;
    if (ver >= 5.0) {
      matched++;
      final lang = (item['language'] as String?) ?? 'unknown';
      langCounts[lang] = (langCounts[lang] ?? 0) + 1;
    }
  }
  print(jsonEncode({'matched': matched, 'languages': langCounts.length}));
}
