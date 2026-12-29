const MAP_CAP: usize = 32768;
const MAP_MASK: usize = MAP_CAP - 1;

fn map_hash(key: i64) -> usize {
    let mut h = (key ^ (key >> 16)).wrapping_mul(1140071481);
    if h < 0 {
        h = h.wrapping_neg();
    }
    (h as usize) & MAP_MASK
}

fn map_put(keys: &mut [i64], vals: &mut [usize], states: &mut [u8], key: i64, val: usize) {
    let mut idx = map_hash(key);
    let mut first_tomb = MAP_CAP;
    for _ in 0..MAP_CAP {
        let st = states[idx];
        if st == 0 {
            if first_tomb < MAP_CAP {
                idx = first_tomb;
            }
            keys[idx] = key;
            vals[idx] = val;
            states[idx] = 1;
            return;
        } else if st == 2 {
            if first_tomb == MAP_CAP {
                first_tomb = idx;
            }
        } else if keys[idx] == key {
            vals[idx] = val;
            return;
        }
        idx = (idx + 1) & MAP_MASK;
    }
    if first_tomb < MAP_CAP {
        keys[first_tomb] = key;
        vals[first_tomb] = val;
        states[first_tomb] = 1;
    }
}

fn map_get(keys: &[i64], vals: &[usize], states: &[u8], key: i64) -> usize {
    let mut idx = map_hash(key);
    for _ in 0..MAP_CAP {
        let st = states[idx];
        if st == 0 {
            return 0;
        }
        if st == 1 && keys[idx] == key {
            return vals[idx];
        }
        idx = (idx + 1) & MAP_MASK;
    }
    0
}

fn map_remove(keys: &[i64], states: &mut [u8], key: i64) {
    let mut idx = map_hash(key);
    for _ in 0..MAP_CAP {
        let st = states[idx];
        if st == 0 {
            return;
        }
        if st == 1 && keys[idx] == key {
            states[idx] = 2;
            return;
        }
        idx = (idx + 1) & MAP_MASK;
    }
}

fn unlink(next: &mut [usize], before: &mut [usize], at: usize) {
    let a = before[at];
    let b = next[at];
    next[a] = b;
    before[b] = a;
}

fn move_first(next: &mut [usize], before: &mut [usize], at: usize) {
    let b = next[0];
    next[0] = at;
    before[at] = 0;
    next[at] = b;
    before[b] = at;
}

fn main() {
    let room = 10000usize;
    let mut next = vec![0usize; 10001];
    let mut before = vec![0usize; 10001];
    let mut keys = vec![0i64; 10001];
    let mut values = vec![0i64; 10001];
    let mut m_keys = vec![0i64; MAP_CAP];
    let mut m_vals = vec![0usize; MAP_CAP];
    let mut m_states = vec![0u8; MAP_CAP];
    let mut used = 0usize;
    let mut hits = 0i64;
    let mut sum = 0i64;
    let mut state = 42i64;
    for i in 0..5_000_000i64 {
        state = (state.wrapping_mul(1103515245).wrapping_add(12345)) & 2147483647;
        let key = (state >> 8) % 15000;
        let found = map_get(&m_keys, &m_vals, &m_states, key);
        if found != 0 {
            hits += 1;
            sum += values[found];
            unlink(&mut next, &mut before, found);
            move_first(&mut next, &mut before, found);
        } else {
            let mut at = used + 1;
            if used < room {
                used += 1;
            } else {
                at = before[0];
                unlink(&mut next, &mut before, at);
                map_remove(&m_keys, &mut m_states, keys[at]);
            }
            keys[at] = key;
            values[at] = i & 1023;
            map_put(&mut m_keys, &mut m_vals, &mut m_states, key, at);
            move_first(&mut next, &mut before, at);
        }
    }
    println!("{}", hits * 1000003 + sum);
}
