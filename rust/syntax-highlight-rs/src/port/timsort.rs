//! V8's `Array.prototype.sort` (TimSort, `third_party/v8/builtins/array-sort.tq`), for comparators that are not
//! consistent: `highlightAuto`'s ranks languages by relevance but puts a grammar after the one it is a superset
//! of on a tie, so the result depends on the order V8 compares in.

const MIN_GALLOP: usize = 7;

struct State<'a, T, F> {
    a: &'a mut [T],
    cmp: F,
    min_gallop: usize,
    runs: Vec<(usize, usize)>,
}

/// Sorts `items` as V8 does with `compare` (negative: `a` first).
pub fn sort<T: Clone, F: FnMut(&T, &T) -> f64>(items: &mut [T], cmp: F) {
    let n = items.len();
    if n < 2 {
        return;
    }
    let mut s = State {
        a: items,
        cmp,
        min_gallop: MIN_GALLOP,
        runs: Vec::new(),
    };
    let (mut low, mut remaining) = (0, n);
    let min_run = min_run_length(n);
    while remaining != 0 {
        let mut run = s.count_and_make_run(low, low + remaining);
        if run < min_run {
            let forced = min_run.min(remaining);
            s.binary_insertion_sort(low, low + run, low + forced);
            run = forced;
        }
        s.runs.push((low, run));
        s.merge_collapse();
        low += run;
        remaining -= run;
    }
    while s.runs.len() > 1 {
        let mut n = s.runs.len() - 2;
        if n > 0 && s.runs[n - 1].1 < s.runs[n + 1].1 {
            n -= 1;
        }
        s.merge_at(n);
    }
}

fn min_run_length(mut n: usize) -> usize {
    let mut r = 0;
    while n >= 64 {
        r |= n & 1;
        n >>= 1;
    }
    n + r
}

impl<T: Clone, F: FnMut(&T, &T) -> f64> State<'_, T, F> {
    fn c(&mut self, x: &T, y: &T) -> f64 {
        (self.cmp)(x, y)
    }

    fn count_and_make_run(&mut self, low_arg: usize, high: usize) -> usize {
        let low = low_arg + 1;
        if low == high {
            return 1;
        }
        let mut run = 2;
        let (el, pre) = (self.a[low].clone(), self.a[low - 1].clone());
        let descending = self.c(&el, &pre) < 0.0;
        let mut previous = el;
        for idx in low + 1..high {
            let current = self.a[idx].clone();
            let order = self.c(&current, &previous);
            if descending {
                if order >= 0.0 {
                    break;
                }
            } else if order < 0.0 {
                break;
            }
            previous = current;
            run += 1;
        }
        if descending {
            self.a[low_arg..low_arg + run].reverse();
        }
        run
    }

    fn binary_insertion_sort(&mut self, low: usize, start_arg: usize, high: usize) {
        let mut start = if low == start_arg {
            start_arg + 1
        } else {
            start_arg
        };
        while start < high {
            let (mut left, mut right) = (low, start);
            let pivot = self.a[start].clone();
            while left < right {
                let mid = left + ((right - left) >> 1);
                let m = self.a[mid].clone();
                if self.c(&pivot, &m) < 0.0 {
                    right = mid;
                } else {
                    left = mid + 1;
                }
            }
            self.a[left..=start].rotate_right(1);
            start += 1;
        }
    }

    fn merge_collapse(&mut self) {
        while self.runs.len() > 1 {
            let mut n = self.runs.len() - 2;
            let established = |runs: &[(usize, usize)], n: usize| {
                n < 2 || runs[n - 2].1 > runs[n - 1].1 + runs[n].1
            };
            if !established(&self.runs, n + 1) || !established(&self.runs, n) {
                if self.runs[n - 1].1 < self.runs[n + 1].1 {
                    n -= 1;
                }
                self.merge_at(n);
            } else if self.runs[n].1 <= self.runs[n + 1].1 {
                self.merge_at(n);
            } else {
                break;
            }
        }
    }

    fn merge_at(&mut self, i: usize) {
        let (mut base_a, mut len_a) = self.runs[i];
        let (base_b, mut len_b) = self.runs[i + 1];
        self.runs[i].1 = len_a + len_b;
        self.runs.remove(i + 1);
        let key = self.a[base_b].clone();
        let k = gallop_right(self, Src::Work, &key, base_a, len_a, 0);
        base_a += k;
        len_a -= k;
        if len_a == 0 {
            return;
        }
        let key = self.a[base_a + len_a - 1].clone();
        len_b = gallop_left(self, Src::Work, &key, base_b, len_b, len_b - 1);
        if len_b == 0 {
            return;
        }
        if len_a <= len_b {
            self.merge_low(base_a, len_a, base_b, len_b);
        } else {
            self.merge_high(base_a, len_a, base_b, len_b);
        }
    }

    fn merge_low(&mut self, base_a: usize, mut len_a: usize, base_b: usize, mut len_b: usize) {
        let temp: Vec<T> = self.a[base_a..base_a + len_a].to_vec();
        let (mut dest, mut ct, mut cb) = (base_a, 0usize, base_b);
        self.a[dest] = self.a[cb].clone();
        dest += 1;
        cb += 1;
        len_b -= 1;
        let copy_b = 'merge: {
            if len_b == 0 {
                break 'merge false;
            }
            if len_a == 1 {
                break 'merge true;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0usize, 0usize);
                loop {
                    let (x, y) = (self.a[cb].clone(), temp[ct].clone());
                    if self.c(&x, &y) < 0.0 {
                        self.a[dest] = x;
                        dest += 1;
                        cb += 1;
                        wins_b += 1;
                        len_b -= 1;
                        wins_a = 0;
                        if len_b == 0 {
                            break 'merge false;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    } else {
                        self.a[dest] = y;
                        dest += 1;
                        ct += 1;
                        wins_a += 1;
                        len_a -= 1;
                        wins_b = 0;
                        if len_a == 1 {
                            break 'merge true;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    let key = self.a[cb].clone();
                    wins_a = gallop_right(self, Src::Temp(&temp), &key, ct, len_a, 0);
                    if wins_a > 0 {
                        self.a[dest..dest + wins_a].clone_from_slice(&temp[ct..ct + wins_a]);
                        dest += wins_a;
                        ct += wins_a;
                        len_a -= wins_a;
                        if len_a == 1 {
                            break 'merge true;
                        }
                        if len_a == 0 {
                            break 'merge false;
                        }
                    }
                    self.a[dest] = self.a[cb].clone();
                    dest += 1;
                    cb += 1;
                    len_b -= 1;
                    if len_b == 0 {
                        break 'merge false;
                    }
                    let key = temp[ct].clone();
                    wins_b = gallop_left(self, Src::Work, &key, cb, len_b, 0);
                    if wins_b > 0 {
                        self.copy_within(cb, dest, wins_b);
                        dest += wins_b;
                        cb += wins_b;
                        len_b -= wins_b;
                        if len_b == 0 {
                            break 'merge false;
                        }
                    }
                    self.a[dest] = temp[ct].clone();
                    dest += 1;
                    ct += 1;
                    len_a -= 1;
                    if len_a == 1 {
                        break 'merge true;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        if copy_b {
            self.copy_within(cb, dest, len_b);
            self.a[dest + len_b] = temp[ct].clone();
        } else if len_a > 0 {
            self.a[dest..dest + len_a].clone_from_slice(&temp[ct..ct + len_a]);
        }
    }

    fn merge_high(&mut self, base_a: usize, mut len_a: usize, base_b: usize, mut len_b: usize) {
        let temp: Vec<T> = self.a[base_b..base_b + len_b].to_vec();
        // Cursors as signed: they step one below their run.
        let mut dest = (base_b + len_b - 1) as isize;
        let mut ct = len_b as isize - 1;
        let mut ca = (base_a + len_a - 1) as isize;
        self.a[dest as usize] = self.a[ca as usize].clone();
        dest -= 1;
        ca -= 1;
        len_a -= 1;
        let copy_a = 'merge: {
            if len_a == 0 {
                break 'merge false;
            }
            if len_b == 1 {
                break 'merge true;
            }
            let mut min_gallop = self.min_gallop;
            loop {
                let (mut wins_a, mut wins_b) = (0usize, 0usize);
                loop {
                    let (x, y) = (temp[ct as usize].clone(), self.a[ca as usize].clone());
                    if self.c(&x, &y) < 0.0 {
                        self.a[dest as usize] = y;
                        dest -= 1;
                        ca -= 1;
                        wins_a += 1;
                        len_a -= 1;
                        wins_b = 0;
                        if len_a == 0 {
                            break 'merge false;
                        }
                        if wins_a >= min_gallop {
                            break;
                        }
                    } else {
                        self.a[dest as usize] = x;
                        dest -= 1;
                        ct -= 1;
                        wins_b += 1;
                        len_b -= 1;
                        wins_a = 0;
                        if len_b == 1 {
                            break 'merge true;
                        }
                        if wins_b >= min_gallop {
                            break;
                        }
                    }
                }
                min_gallop += 1;
                let mut first = true;
                while wins_a >= MIN_GALLOP || wins_b >= MIN_GALLOP || first {
                    first = false;
                    min_gallop = min_gallop.saturating_sub(1).max(1);
                    self.min_gallop = min_gallop;
                    let key = temp[ct as usize].clone();
                    let k = gallop_right(self, Src::Work, &key, base_a, len_a, len_a - 1);
                    wins_a = len_a - k;
                    if wins_a > 0 {
                        dest -= wins_a as isize;
                        ca -= wins_a as isize;
                        self.copy_within((ca + 1) as usize, (dest + 1) as usize, wins_a);
                        len_a -= wins_a;
                        if len_a == 0 {
                            break 'merge false;
                        }
                    }
                    self.a[dest as usize] = temp[ct as usize].clone();
                    dest -= 1;
                    ct -= 1;
                    len_b -= 1;
                    if len_b == 1 {
                        break 'merge true;
                    }
                    let key = self.a[ca as usize].clone();
                    let k = gallop_left(self, Src::Temp(&temp), &key, 0, len_b, len_b - 1);
                    wins_b = len_b - k;
                    if wins_b > 0 {
                        dest -= wins_b as isize;
                        ct -= wins_b as isize;
                        let (from, to) = ((ct + 1) as usize, (dest + 1) as usize);
                        self.a[to..to + wins_b].clone_from_slice(&temp[from..from + wins_b]);
                        len_b -= wins_b;
                        if len_b == 1 {
                            break 'merge true;
                        }
                        if len_b == 0 {
                            break 'merge false;
                        }
                    }
                    self.a[dest as usize] = self.a[ca as usize].clone();
                    dest -= 1;
                    ca -= 1;
                    len_a -= 1;
                    if len_a == 0 {
                        break 'merge false;
                    }
                }
                min_gallop += 1;
                self.min_gallop = min_gallop;
            }
        };
        if copy_a {
            dest -= len_a as isize;
            ca -= len_a as isize;
            self.copy_within((ca + 1) as usize, (dest + 1) as usize, len_a);
            self.a[dest as usize] = temp[ct as usize].clone();
        } else if len_b > 0 {
            let to = (dest - (len_b as isize - 1)) as usize;
            self.a[to..to + len_b].clone_from_slice(&temp[..len_b]);
        }
    }

    fn copy_within(&mut self, from: usize, to: usize, len: usize) {
        if from < to {
            for i in (0..len).rev() {
                self.a[to + i] = self.a[from + i].clone();
            }
        } else {
            for i in 0..len {
                self.a[to + i] = self.a[from + i].clone();
            }
        }
    }
}

/// The array a gallop reads: the work array or a merge's temp copy.
enum Src<'t, T> {
    Work,
    Temp(&'t [T]),
}

fn at<T: Clone, F>(s: &State<'_, T, F>, src: &Src<'_, T>, i: usize) -> T {
    match src {
        Src::Work => s.a[i].clone(),
        Src::Temp(t) => t[i].clone(),
    }
}

/// `GallopLeft`: where `key` goes in the sorted `[base, base + len)`, left of equal elements.
fn gallop_left<T: Clone, F: FnMut(&T, &T) -> f64>(
    s: &mut State<'_, T, F>,
    src: Src<'_, T>,
    key: &T,
    base: usize,
    len: usize,
    hint: usize,
) -> usize {
    let (mut last, mut offset) = (0usize, 1usize);
    let el = at(s, &src, base + hint);
    if s.c(&el, key) < 0.0 {
        let max = len - hint;
        while offset < max {
            let el = at(s, &src, base + hint + offset);
            if s.c(&el, key) >= 0.0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        last += hint;
        offset += hint;
    } else {
        let max = hint + 1;
        while offset < max {
            let el = at(s, &src, base + hint - offset);
            if s.c(&el, key) < 0.0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        let tmp = last;
        last = hint + 1 - offset;
        offset = hint - tmp;
        return binary_left(s, &src, key, base, last, offset);
    }
    binary_left(s, &src, key, base, last + 1, offset)
}

fn binary_left<T: Clone, F: FnMut(&T, &T) -> f64>(
    s: &mut State<'_, T, F>,
    src: &Src<'_, T>,
    key: &T,
    base: usize,
    mut last: usize,
    mut offset: usize,
) -> usize {
    while last < offset {
        let m = last + ((offset - last) >> 1);
        let el = at(s, src, base + m);
        if s.c(&el, key) < 0.0 {
            last = m + 1;
        } else {
            offset = m;
        }
    }
    offset
}

/// `GallopRight`: where `key` goes in the sorted `[base, base + len)`, right of equal elements.
fn gallop_right<T: Clone, F: FnMut(&T, &T) -> f64>(
    s: &mut State<'_, T, F>,
    src: Src<'_, T>,
    key: &T,
    base: usize,
    len: usize,
    hint: usize,
) -> usize {
    let (mut last, mut offset) = (0usize, 1usize);
    let el = at(s, &src, base + hint);
    if s.c(key, &el) < 0.0 {
        let max = hint + 1;
        while offset < max {
            let el = at(s, &src, base + hint - offset);
            if s.c(key, &el) >= 0.0 {
                break;
            }
            last = offset;
            offset = (offset << 1) + 1;
        }
        offset = offset.min(max);
        let tmp = last;
        last = hint + 1 - offset;
        offset = hint - tmp;
        return binary_right(s, &src, key, base, last, offset);
    }
    let max = len - hint;
    while offset < max {
        let el = at(s, &src, base + hint + offset);
        if s.c(key, &el) < 0.0 {
            break;
        }
        last = offset;
        offset = (offset << 1) + 1;
    }
    offset = offset.min(max);
    binary_right(s, &src, key, base, last + hint + 1, offset + hint)
}

fn binary_right<T: Clone, F: FnMut(&T, &T) -> f64>(
    s: &mut State<'_, T, F>,
    src: &Src<'_, T>,
    key: &T,
    base: usize,
    mut last: usize,
    mut offset: usize,
) -> usize {
    while last < offset {
        let m = last + ((offset - last) >> 1);
        let el = at(s, src, base + m);
        if s.c(key, &el) < 0.0 {
            offset = m;
        } else {
            last = m + 1;
        }
    }
    offset
}

#[cfg(test)]
mod tests {
    use super::sort;

    #[test]
    fn sorts_stably_like_any_stable_sort_with_a_consistent_comparator() {
        let mut seed = 7u64;
        for n in [0usize, 1, 2, 5, 63, 64, 65, 192, 500, 2000] {
            let mut items: Vec<(u64, usize)> = (0..n)
                .map(|i| {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((seed >> 33) % 13, i)
                })
                .collect();
            let mut expected = items.clone();
            expected.sort_by_key(|x| std::cmp::Reverse(x.0));
            sort(&mut items, |a, b| b.0 as f64 - a.0 as f64);
            assert_eq!(items, expected, "n = {n}");
        }
    }
}
