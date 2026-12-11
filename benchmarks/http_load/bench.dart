import 'dart:convert';
import 'dart:io';

Future<void> main() async {
  final port = int.tryParse(Platform.environment['PORT'] ?? '') ?? 18083;
  final server = await HttpServer.bind('127.0.0.1', port);
  await for (final req in server) {
    if (req.uri.path == '/json') {
      req.response.headers.contentType = ContentType.json;
      req.response.write(jsonEncode({
        'status': 'ok',
        'service': 'dart-bench',
        'version': 1,
      }));
    } else {
      req.response.statusCode = 404;
    }
    await req.response.close();
  }
}
