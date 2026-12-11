import 'dart:convert';
import 'dart:ffi';

final class _Utf8 extends Opaque {}

typedef _OpenC = Int32 Function(Pointer<_Utf8>, Pointer<Pointer<Void>>);
typedef _OpenD = int Function(Pointer<_Utf8>, Pointer<Pointer<Void>>);
typedef _CloseC = Int32 Function(Pointer<Void>);
typedef _CloseD = int Function(Pointer<Void>);
typedef _ExecC = Int32 Function(
  Pointer<Void>,
  Pointer<_Utf8>,
  Pointer<Void>,
  Pointer<Void>,
  Pointer<Void>,
);
typedef _ExecD = int Function(
  Pointer<Void>,
  Pointer<_Utf8>,
  Pointer<Void>,
  Pointer<Void>,
  Pointer<Void>,
);
typedef _PrepC = Int32 Function(
  Pointer<Void>,
  Pointer<_Utf8>,
  Int32,
  Pointer<Pointer<Void>>,
  Pointer<Void>,
);
typedef _PrepD = int Function(
  Pointer<Void>,
  Pointer<_Utf8>,
  int,
  Pointer<Pointer<Void>>,
  Pointer<Void>,
);
typedef _StmtC = Int32 Function(Pointer<Void>);
typedef _StmtD = int Function(Pointer<Void>);
typedef _BindIntC = Int32 Function(Pointer<Void>, Int32, Int64);
typedef _BindIntD = int Function(Pointer<Void>, int, int);
typedef _BindTextC = Int32 Function(
  Pointer<Void>,
  Int32,
  Pointer<_Utf8>,
  Int32,
  Pointer<Void>,
);
typedef _BindTextD = int Function(
  Pointer<Void>,
  int,
  Pointer<_Utf8>,
  int,
  Pointer<Void>,
);
typedef _ColIntC = Int64 Function(Pointer<Void>, Int32);
typedef _ColIntD = int Function(Pointer<Void>, int);

typedef _CallocC = Pointer<Void> Function(IntPtr, IntPtr);
typedef _CallocD = Pointer<Void> Function(int, int);
typedef _FreeC = Void Function(Pointer<Void>);
typedef _FreeD = void Function(Pointer<Void>);

void main() {
  final libc = DynamicLibrary.process();
  final callocFn = libc.lookupFunction<_CallocC, _CallocD>('calloc');
  final freeFn = libc.lookupFunction<_FreeC, _FreeD>('free');

  Pointer<_Utf8> toCstr(String s) {
    final units = utf8.encode(s);
    final ptr = callocFn(units.length + 1, 1).cast<Uint8>();
    ptr.asTypedList(units.length).setAll(0, units);
    ptr[units.length] = 0;
    return ptr.cast<_Utf8>();
  }

  final lib = DynamicLibrary.open('libsqlite3.so.0');
  final openFn = lib.lookupFunction<_OpenC, _OpenD>('sqlite3_open');
  final closeFn = lib.lookupFunction<_CloseC, _CloseD>('sqlite3_close');
  final execFn = lib.lookupFunction<_ExecC, _ExecD>('sqlite3_exec');
  final prepFn = lib.lookupFunction<_PrepC, _PrepD>('sqlite3_prepare_v2');
  final stepFn = lib.lookupFunction<_StmtC, _StmtD>('sqlite3_step');
  final finFn = lib.lookupFunction<_StmtC, _StmtD>('sqlite3_finalize');
  final resetFn = lib.lookupFunction<_StmtC, _StmtD>('sqlite3_reset');
  final bindIntFn = lib.lookupFunction<_BindIntC, _BindIntD>(
    'sqlite3_bind_int64',
  );
  final bindTextFn = lib.lookupFunction<_BindTextC, _BindTextD>(
    'sqlite3_bind_text',
  );
  final colIntFn = lib.lookupFunction<_ColIntC, _ColIntD>(
    'sqlite3_column_int64',
  );

  final dbBox = callocFn(1, 8).cast<Pointer<Void>>();
  final memStr = toCstr(':memory:');
  openFn(memStr, dbBox);
  freeFn(memStr.cast<Void>());
  final db = dbBox.value;
  freeFn(dbBox.cast<Void>());

  void runExec(String sql) {
    final s = toCstr(sql);
    execFn(db, s, nullptr, nullptr, nullptr);
    freeFn(s.cast<Void>());
  }

  runExec(
    'CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, score INTEGER)',
  );
  runExec('BEGIN');

  final stmtBox = callocFn(1, 8).cast<Pointer<Void>>();
  final insSql = toCstr(
    'INSERT INTO items (id, name, score) VALUES (?1, ?2, ?3)',
  );
  prepFn(db, insSql, -1, stmtBox, nullptr);
  freeFn(insSql.cast<Void>());
  final stmt = stmtBox.value;
  freeFn(stmtBox.cast<Void>());

  for (var i = 0; i < 10000; i++) {
    bindIntFn(stmt, 1, i);
    final namePtr = toCstr('item_$i');
    bindTextFn(stmt, 2, namePtr, -1, nullptr);
    bindIntFn(stmt, 3, (i * 37) % 1000);
    stepFn(stmt);
    resetFn(stmt);
    freeFn(namePtr.cast<Void>());
  }
  finFn(stmt);
  runExec('COMMIT');

  final qBox = callocFn(1, 8).cast<Pointer<Void>>();
  final qSql = toCstr(
    'SELECT COUNT(*), SUM(score) FROM items WHERE score >= 500',
  );
  prepFn(db, qSql, -1, qBox, nullptr);
  freeFn(qSql.cast<Void>());
  final qStmt = qBox.value;
  freeFn(qBox.cast<Void>());
  stepFn(qStmt);
  final cnt = colIntFn(qStmt, 0);
  final total = colIntFn(qStmt, 1);
  finFn(qStmt);
  closeFn(db);
  print('count=$cnt sum=$total');
}
