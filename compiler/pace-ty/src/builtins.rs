use crate::ty::Ty;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinTy {
    Void,
    Never,
    Bool,
    Int,
    Float,
    String,
    Any,
    OptString,
    ListInt,
    ListString,
    Bytes,
    RawPtr,
    MapStringString,
    ResVoidString,
    ResIntString,
    ResStringString,
    ResAnyString,
    ResBytesString,
    ResListIntString,
    ResListStringString,
    ResListAnyString,
    ResMapStrAnyString,
    ClosureVoid,
}

impl BuiltinTy {
    pub fn to_ty(self) -> Ty {
        match self {
            BuiltinTy::Void => Ty::Void,
            BuiltinTy::Never => Ty::Never,
            BuiltinTy::Bool => Ty::Bool,
            BuiltinTy::Int => Ty::Int,
            BuiltinTy::Float => Ty::Float,
            BuiltinTy::String => Ty::String,
            BuiltinTy::Any => Ty::Any,
            BuiltinTy::OptString => Ty::Optional(Box::new(Ty::String)),
            BuiltinTy::ListInt => Ty::List(Box::new(Ty::Int)),
            BuiltinTy::ListString => Ty::List(Box::new(Ty::String)),
            BuiltinTy::Bytes => Ty::Bytes,
            BuiltinTy::RawPtr => Ty::Ptr(Box::new(Ty::Void)),
            BuiltinTy::MapStringString => Ty::Map(Box::new(Ty::String), Box::new(Ty::String)),
            BuiltinTy::ResVoidString => Ty::Result(Box::new(Ty::Void), Box::new(Ty::String)),
            BuiltinTy::ResIntString => Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            BuiltinTy::ResStringString => Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            BuiltinTy::ResAnyString => Ty::Result(Box::new(Ty::Any), Box::new(Ty::String)),
            BuiltinTy::ResBytesString => Ty::Result(Box::new(Ty::Bytes), Box::new(Ty::String)),
            BuiltinTy::ResListIntString => {
                Ty::Result(Box::new(Ty::List(Box::new(Ty::Int))), Box::new(Ty::String))
            }
            BuiltinTy::ResListStringString => Ty::Result(
                Box::new(Ty::List(Box::new(Ty::String))),
                Box::new(Ty::String),
            ),
            BuiltinTy::ResListAnyString => {
                Ty::Result(Box::new(Ty::List(Box::new(Ty::Any))), Box::new(Ty::String))
            }
            BuiltinTy::ResMapStrAnyString => Ty::Result(
                Box::new(Ty::Map(Box::new(Ty::String), Box::new(Ty::Any))),
                Box::new(Ty::String),
            ),
            BuiltinTy::ClosureVoid => Ty::Closure(vec![], Box::new(Ty::Void)),
        }
    }
}

/// Shared signature table for all `pace_*` runtime builtins.
/// Used by both `pace-ty` (arity/type validation + return type) and `pace-mir` (lowering).
pub fn lookup_pace_builtin(name: &str) -> Option<(&'static [BuiltinTy], BuiltinTy)> {
    use BuiltinTy::*;
    const P0: &[BuiltinTy] = &[];
    const P_INT: &[BuiltinTy] = &[Int];
    const P_INT_INT: &[BuiltinTy] = &[Int, Int];
    const P_INT_INT_INT: &[BuiltinTy] = &[Int, Int, Int];
    const P_INT_STR: &[BuiltinTy] = &[Int, String];
    const P_INT_STR_INT: &[BuiltinTy] = &[Int, String, Int];
    const P_INT_STR_STR: &[BuiltinTy] = &[Int, String, String];
    const P_INT_LIST_STR: &[BuiltinTy] = &[Int, ListString];
    const P_INT_BYTES: &[BuiltinTy] = &[Int, Bytes];
    const P_INT_STR_STR_INT: &[BuiltinTy] = &[Int, String, String, Int];
    const P_FLOAT: &[BuiltinTy] = &[Float];
    const P_FLOAT_FLOAT: &[BuiltinTy] = &[Float, Float];
    const P_STR: &[BuiltinTy] = &[String];
    const P_STR_STR: &[BuiltinTy] = &[String, String];
    const P_STR_INT: &[BuiltinTy] = &[String, Int];
    const P_STR_INT_INT: &[BuiltinTy] = &[String, Int, Int];
    const P_STR_BYTES: &[BuiltinTy] = &[String, Bytes];
    const P_BYTES: &[BuiltinTy] = &[Bytes];
    const P_BYTES_INT: &[BuiltinTy] = &[Bytes, Int];
    const P_BYTES_BYTES: &[BuiltinTy] = &[Bytes, Bytes];
    const P_BYTES_BYTES_INT_INT: &[BuiltinTy] = &[Bytes, Bytes, Int, Int];
    const P_LIST_STR: &[BuiltinTy] = &[ListString];
    const P_LIST_INT_LIST_INT_INT: &[BuiltinTy] = &[ListInt, ListInt, Int];
    const P_7INT: &[BuiltinTy] = &[Int, Int, Int, Int, Int, Int, Int];
    const P_CLOSURE_VOID: &[BuiltinTy] = &[ClosureVoid];
    const P_INT_CLOSURE_VOID: &[BuiltinTy] = &[Int, ClosureVoid];

    match name {
        // Console & Test
        "pace_eprintln" => Some((P_STR, Void)),
        "pace_read_line" => Some((P0, ResStringString)),
        "pace_test_mark_used" | "pace_test_mark_failed" => Some((P0, Void)),
        "pace_test_register_finish" => Some((P_CLOSURE_VOID, Void)),
        "pace_test_catch_panic" => Some((P_CLOSURE_VOID, OptString)),

        // Process & Env
        "pace_process_exit" => Some((P_INT, Never)),
        "pace_process_cwd" => Some((P0, String)),
        "pace_process_args" => Some((P0, ListString)),
        "pace_process_exec" => Some((P_STR, ResIntString)),
        "pace_process_run_raw" => Some((P_STR, ResListStringString)),
        "pace_process_run_args" => Some((P_LIST_STR, ResListStringString)),
        "pace_env_get" => Some((P_STR, OptString)),
        "pace_env_set" => Some((P_STR_STR, Void)),
        "pace_env_remove" => Some((P_STR, Void)),
        "pace_env_has" => Some((P_STR, Bool)),
        "pace_env_vars" => Some((P0, MapStringString)),

        // OS & Path
        "pace_os_name" | "pace_os_arch" | "pace_os_temp_dir" | "pace_os_hostname" => {
            Some((P0, String))
        }
        "pace_os_home_dir" => Some((P0, OptString)),
        "pace_os_cpus" | "pace_os_pid" => Some((P0, Int)),
        "pace_os_random_bytes" => Some((P_INT, ResBytesString)),
        "pace_path_join" => Some((P_STR_STR, String)),
        "pace_path_dirname" | "pace_path_basename" | "pace_path_ext" => Some((P_STR, String)),

        // Time & DateTime
        "pace_time_now_ms" | "pace_time_monotonic_ms" | "pace_time_monotonic_ns" => Some((P0, Int)),
        "pace_time_sleep_ms" => Some((P_INT, Void)),
        "pace_datetime_utc_parts" | "pace_datetime_local_parts" => Some((P_INT, ListInt)),
        "pace_datetime_from_utc_parts" | "pace_datetime_from_local_parts" => {
            Some((P_7INT, ResIntString))
        }

        // Filesystem
        "pace_file_exists" | "pace_dir_exists" => Some((P_STR, Bool)),
        "pace_file_read_text" => Some((P_STR, ResStringString)),
        "pace_file_read_bytes" => Some((P_STR, ResBytesString)),
        "pace_file_write_text" | "pace_file_append_text" => Some((P_STR_STR, ResVoidString)),
        "pace_file_write_bytes" => Some((P_STR_BYTES, ResVoidString)),
        "pace_file_remove" | "pace_dir_make" | "pace_dir_make_all" | "pace_dir_remove" => {
            Some((P_STR, ResVoidString))
        }
        "pace_file_copy" | "pace_file_move" => Some((P_STR_STR, ResVoidString)),
        "pace_file_size" => Some((P_STR, ResIntString)),
        "pace_dir_list" => Some((P_STR, ResListStringString)),
        "pace_fh_open" => Some((P_STR_STR, ResIntString)),
        "pace_fh_eof" => Some((P_INT, Bool)),
        "pace_fh_read_line" => Some((P_INT, ResStringString)),
        "pace_fh_read_bytes" => Some((P_INT_INT, ResBytesString)),
        "pace_fh_write_text" => Some((P_INT_STR, ResVoidString)),
        "pace_fh_write_bytes" => Some((P_INT_BYTES, ResVoidString)),
        "pace_fh_flush" => Some((P_INT, ResVoidString)),
        "pace_fh_close" => Some((P_INT, Void)),

        // Math
        "pace_math_sqrt" | "pace_math_abs" | "pace_math_round" | "pace_math_floor"
        | "pace_math_ceil" | "pace_math_sin" | "pace_math_cos" | "pace_math_tan"
        | "pace_math_log" | "pace_math_exp" => Some((P_FLOAT, Float)),
        "pace_math_pow" | "pace_math_atan2" => Some((P_FLOAT_FLOAT, Float)),
        "pace_math_is_nan" => Some((P_FLOAT, Bool)),
        "pace_math_random" => Some((P0, Float)),

        // Networking, TLS & WebSockets
        "pace_fiber_yield_ms" => Some((P_INT, Void)),
        "pace_reactor_run_workers_closure" => Some((P_INT_CLOSURE_VOID, Void)),
        "pace_reactor_worker_id" => Some((P0, Int)),
        "pace_mutex_new" => Some((P0, Int)),
        "pace_mutex_lock" | "pace_mutex_unlock" | "pace_mutex_free" => Some((P_INT, Void)),
        "pace_notify_new" => Some((P0, Int)),
        "pace_notify_free" | "pace_notify_wake" => Some((P_INT, Void)),
        "pace_notify_epoch" => Some((P_INT, Int)),
        "pace_notify_wait" => Some((P_INT_INT_INT, Bool)),
        "pace_notify_wait_many" => Some((P_LIST_INT_LIST_INT_INT, Bool)),
        "pace_arena_new" | "pace_arena_used" | "pace_arena_capacity" => Some((P_INT, Int)),
        "pace_arena_alloc" => Some((P_INT_INT_INT, RawPtr)),
        "pace_arena_reset" | "pace_arena_free" => Some((P_INT, Void)),
        "pace_signal_install"
        | "pace_signal_pending"
        | "pace_signal_take"
        | "pace_signal_reset" => Some((P_INT, Int)),
        "pace_net_close" | "pace_tls_close" => Some((P_INT, Void)),
        "pace_net_tcp_connect" | "pace_tls_connect" => Some((P_STR_INT_INT, ResIntString)),
        "pace_tls_upgrade" => Some((P_INT_STR_INT, ResIntString)),
        "pace_net_tcp_listen" | "pace_net_tcp_listen_reuseport" => {
            Some((P_STR_INT_INT, ResIntString))
        }
        "pace_net_tcp_accept" => Some((P_INT_INT, ResIntString)),
        "pace_net_local_port" => Some((P_INT, ResIntString)),
        "pace_net_peer_addr" => Some((P_INT, ResStringString)),
        "pace_net_send" | "pace_tls_send" => Some((P_INT_STR, ResIntString)),
        "pace_net_send_bytes" | "pace_tls_send_bytes" => Some((P_INT_BYTES, ResIntString)),
        "pace_net_send_all_pair" => Some((P_INT_STR_STR, ResVoidString)),
        "pace_net_send_all_vec" => Some((P_INT_LIST_STR, ResVoidString)),
        "pace_net_recv" | "pace_tls_recv" => Some((P_INT_INT_INT, ResStringString)),
        "pace_net_recv_bytes" | "pace_tls_recv_bytes" => Some((P_INT_INT_INT, ResBytesString)),
        "pace_net_tcp_set_nodelay"
        | "pace_tls_set_nodelay"
        | "pace_net_tcp_shutdown"
        | "pace_net_udp_set_broadcast" => Some((P_INT_INT, ResVoidString)),
        "pace_net_udp_bind" => Some((P_STR_INT, ResIntString)),
        "pace_net_udp_send_to" => Some((P_INT_STR_STR_INT, ResIntString)),
        "pace_net_udp_recv_from" => Some((P_INT_INT_INT, ResListStringString)),
        "pace_net_udp_join_multicast" | "pace_net_udp_leave_multicast" => {
            Some((P_INT_STR_STR, ResVoidString))
        }
        "pace_net_resolve" => Some((P_STR, ResListStringString)),
        "pace_ws_accept_key" => Some((P_STR, String)),
        "pace_http_parse_head" => Some((P_STR, ResListStringString)),
        "pace_http_scan_meta" => Some((P_STR, ListString)),

        // Cryptography (`ring`)
        "pace_crypto_sha256" => Some((P_BYTES, Bytes)),
        "pace_crypto_hmac_sha256" => Some((P_BYTES_BYTES, Bytes)),
        "pace_crypto_pbkdf2_sha256" => Some((P_BYTES_BYTES_INT_INT, ResBytesString)),
        "pace_crypto_constant_time_eq" => Some((P_BYTES_BYTES, Bool)),

        // Compression (`miniz_oxide`)
        "pace_compress_gzip" | "pace_compress_deflate" => Some((P_BYTES_INT, ResBytesString)),
        "pace_compress_gunzip" | "pace_compress_inflate" => Some((P_BYTES, ResBytesString)),

        _ => None,
    }
}
