//! Exact weighted selection under a single integer capacity.

use num_integer::Integer;

/// An option consumes capacity and adds one score at each priority.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionScore {
    pub weight: u32,
    pub score: Vec<i64>,
}

/// Limits on the solver's own storage and work. Input parsing is outside these limits.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub workspace_bytes: usize,
    pub work_units: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            workspace_bytes: 64 * 1024 * 1024,
            work_units: 64 * 1024 * 1024,
        }
    }
}

/// A selected option in original input order, with zero-based indices.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Choice {
    pub family: usize,
    pub option: usize,
}

/// An optimal score and a witness attaining it.
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct Optimum {
    pub score: Vec<i64>,
    pub used_capacity: u32,
    pub choices: Vec<Choice>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("each option must have one score per priority, with at least one priority")]
    ScoreWidth,
    #[error("capacity selection exceeds the work budget")]
    WorkBudget,
    #[error("capacity selection exceeds the workspace budget")]
    WorkspaceBudget,
    #[error("could not allocate capacity selection workspace")]
    Allocation,
    #[error("capacity selection score overflow")]
    ScoreOverflow,
}

fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>, Error> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(count)
        .map_err(|_| Error::Allocation)?;
    buffer.resize(count, value);
    Ok(buffer)
}

struct TraceRow {
    family: usize,
    offset: usize,
    bits: usize,
}

fn choice_bits(last_option: usize) -> usize {
    let last_code = last_option as u32 + 1;
    (u32::BITS - last_code.leading_zeros()) as usize
}

fn packed_words(cells: usize, bits: usize) -> Option<usize> {
    Some(cells.checked_mul(bits)?.div_ceil(u64::BITS as usize))
}

fn record_choice(row: &mut [u64], bits: usize, cell: usize, code: u64) {
    let position = cell * bits;
    let word = position / 64;
    let shift = position % 64;
    let mask = (1 << bits) - 1;
    row[word] = (row[word] & !(mask << shift)) | (code << shift);
    if shift + bits > 64 {
        let spill = 64 - shift;
        row[word + 1] = (row[word + 1] & !(mask >> spill)) | (code >> spill);
    }
}

fn read_choice(row: &[u64], bits: usize, cell: usize) -> usize {
    let position = cell * bits;
    let word = position / 64;
    let shift = position % 64;
    let mut code = row[word] >> shift;
    if shift + bits > 64 {
        code |= row[word + 1] << (64 - shift);
    }
    (code & ((1 << bits) - 1)) as usize
}

fn singleton_options(
    families: &[Vec<OptionScore>],
    capacity: u32,
) -> impl DoubleEndedIterator<Item = (usize, &OptionScore)> {
    families
        .iter()
        .enumerate()
        .filter_map(move |(index, family)| {
            let option = family.first().filter(|option| option.weight <= capacity)?;
            Some((index, option))
        })
}

// One unit in the first priority must outrank the full span of the second.
// Bound every subset rank so the scalar kernel can use ordinary i64 arithmetic.
fn singleton_radix(families: &[Vec<OptionScore>], capacity: u32, cells: usize) -> Option<i128> {
    let (first, second) = singleton_options(families, capacity).fold(
        (0i128, 0i128),
        |(first, second), (_, option)| {
            (
                first + i128::from(option.score[0]).abs(),
                second + i128::from(*option.score.get(1).unwrap_or(&0)).abs(),
            )
        },
    );
    let radix = second + 1;
    let bound = first.checked_mul(radix)?.checked_add(second)?;
    // The remaining radix encodes the tie-break for using less capacity.
    i64::try_from(bound.checked_mul(cells as i128)?).ok()?;
    Some(radix)
}

fn solve_singletons(
    families: &[Vec<OptionScore>],
    capacity: u32,
    priorities: usize,
    cells: usize,
    divisor: u32,
    radix: i128,
    active_families: usize,
) -> Result<Optimum, Error> {
    let words = cells.div_ceil(64);
    let mut ranks = filled(cells, 0i64)?;
    let mut trace = filled(words * active_families, 0u64)?;
    let active = || singleton_options(families, capacity);

    // Rank by score first, then by the negative of the used load. Each cell
    // is an upper limit on that load. Visiting cells in reverse order uses
    // each option once, and a tie keeps the result from before this family.
    for ((_, option), row) in active().zip(trace.chunks_exact_mut(words)) {
        let gain =
            i128::from(option.score[0]) * radix + i128::from(*option.score.get(1).unwrap_or(&0));
        if gain <= 0 {
            // Skipping uses no more capacity and wins an exact tie.
            continue;
        }
        let weight = (option.weight / divisor) as usize;
        let rank_gain = (gain * cells as i128 - weight as i128) as i64;
        for (word, bits) in row.iter_mut().enumerate().rev() {
            let base = word * 64;
            let end = (base + 64).min(cells);
            let start = base.max(weight);
            if start >= end {
                break;
            }
            let mut taken = 0;
            for target in (start..end).rev() {
                let incumbent = ranks[target];
                let candidate = ranks[target - weight] + rank_gain;
                ranks[target] = incumbent.max(candidate);
                taken = (taken << 1) | u64::from(candidate > incumbent);
            }
            *bits = taken << (start - base);
        }
    }

    let mut remaining = cells - 1;
    let mut score = filled(priorities, 0i64)?;
    let mut choices = Vec::new();
    choices
        .try_reserve_exact(active_families)
        .map_err(|_| Error::Allocation)?;
    for ((family, option), row) in active().rev().zip(trace.chunks_exact(words).rev()) {
        if row[remaining / 64] & (1 << (remaining % 64)) != 0 {
            remaining -= (option.weight / divisor) as usize;
            for (sum, gain) in score.iter_mut().zip(&option.score) {
                *sum += gain;
            }
            choices.push(Choice { family, option: 0 });
        }
    }
    choices.reverse();
    Ok(Optimum {
        score,
        used_capacity: (cells - 1 - remaining) as u32 * divisor,
        choices,
    })
}

/// Maximize the sum of the selected option scores, comparing priorities from
/// first to last. Each family may contribute one option or be skipped.
/// At equal scores the result uses the least capacity. Within a table cell,
/// skipping the current family wins a tie, followed by options in input order.
///
/// The work bound charges input option visits, table row copies, and each
/// admissible option for scanning the normalized capacity range at every priority.
/// Workspace includes two score rows and packed replay choices for feasible families.
pub fn solve(
    capacity: u32,
    priorities: usize,
    families: &[Vec<OptionScore>],
    limits: Limits,
) -> Result<Optimum, Error> {
    if priorities == 0 {
        return Err(Error::ScoreWidth);
    }

    let mut input_work = families
        .len()
        .checked_mul(2)
        .filter(|&work| work <= limits.work_units)
        .ok_or(Error::WorkBudget)?;
    let mut maximum_weight = 0u32;
    let mut divisor = 0u32;
    let mut passes = 1usize;
    let mut active_families = 0usize;
    let mut rows_by_width = [0usize; u32::BITS as usize + 1];
    for family in families {
        u32::try_from(family.len()).map_err(|_| Error::WorkspaceBudget)?;
        // The second pass scans each option at most once, plus the last feasible one.
        input_work = family
            .len()
            .checked_mul(2)
            .and_then(|work| input_work.checked_add(work))
            .filter(|&work| work <= limits.work_units)
            .ok_or(Error::WorkBudget)?;
        let mut heaviest = 0;
        let mut last_feasible = None;
        for (index, option) in family.iter().enumerate() {
            if option.score.len() != priorities {
                return Err(Error::ScoreWidth);
            }
            if option.weight <= capacity {
                heaviest = heaviest.max(option.weight);
                if divisor != 1 {
                    divisor = divisor.gcd(&option.weight);
                }
                passes = passes.checked_add(1).ok_or(Error::WorkBudget)?;
                last_feasible = Some(index);
            }
        }
        if let Some(index) = last_feasible {
            maximum_weight = maximum_weight.saturating_add(heaviest);
            active_families += 1;
            rows_by_width[choice_bits(index)] += 1;
            input_work = input_work.checked_add(1).ok_or(Error::WorkBudget)?;
            passes = passes.checked_add(1).ok_or(Error::WorkBudget)?;
        }
    }

    let divisor = divisor.max(1);
    let cells = ((capacity.min(maximum_weight) / divisor) as usize)
        .checked_add(1)
        .ok_or(Error::WorkspaceBudget)?;
    // Allow for reachability, traceback, and adding, comparing and copying scores.
    let work = priorities
        .checked_mul(3)
        .and_then(|width| width.checked_add(2))
        .and_then(|width| width.checked_mul(cells))
        .and_then(|row| row.checked_mul(passes))
        .and_then(|table| table.checked_add(input_work))
        .ok_or(Error::WorkBudget)?;
    if work > limits.work_units {
        return Err(Error::WorkBudget);
    }

    let row_scores = cells * priorities;
    let trace_words = rows_by_width
        .iter()
        .enumerate()
        .filter(|&(_, &count)| count != 0)
        .try_fold(0usize, |total, (bits, &count)| {
            total.checked_add(packed_words(cells, bits)?.checked_mul(count)?)
        })
        .ok_or(Error::WorkspaceBudget)?;
    let workspace = [
        row_scores.checked_mul(2 * size_of::<i128>()),
        cells.checked_mul(2 * size_of::<bool>()),
        trace_words.checked_mul(size_of::<u64>()),
        priorities.checked_mul(size_of::<i128>() + size_of::<i64>()),
        active_families.checked_mul(size_of::<TraceRow>() + size_of::<Choice>()),
    ]
    .into_iter()
    .try_fold(0usize, |sum, bytes| sum.checked_add(bytes?))
    .ok_or(Error::WorkspaceBudget)?;
    if workspace > limits.workspace_bytes {
        return Err(Error::WorkspaceBudget);
    }

    if priorities <= 2 && rows_by_width[1] == active_families {
        if let Some(radix) = singleton_radix(families, capacity, cells) {
            return solve_singletons(
                families,
                capacity,
                priorities,
                cells,
                divisor,
                radix,
                active_families,
            );
        }
    }

    let mut scores = filled(row_scores, 0i128)?;
    let mut next_scores = filled(row_scores, 0i128)?;
    let mut reachable = filled(cells, false)?;
    let mut next_reachable = filled(cells, false)?;
    let mut trace = filled(trace_words, 0u64)?;
    let mut trace_rows = Vec::new();
    trace_rows
        .try_reserve_exact(active_families)
        .map_err(|_| Error::Allocation)?;
    let mut candidate = filled(priorities, 0i128)?;
    reachable[0] = true;

    let mut offset = 0;
    for (family_index, family) in families.iter().enumerate() {
        let Some(last) = family.iter().rposition(|option| option.weight <= capacity) else {
            continue;
        };
        let bits = choice_bits(last);
        let row_words = packed_words(cells, bits).ok_or(Error::WorkspaceBudget)?;
        trace_rows.push(TraceRow {
            family: family_index,
            offset,
            bits,
        });
        let decisions = &mut trace[offset..offset + row_words];
        offset += row_words;
        next_scores.copy_from_slice(&scores);
        next_reachable.copy_from_slice(&reachable);
        for (index, option) in family[..=last].iter().enumerate() {
            if option.weight > capacity {
                continue;
            }
            let weight = (option.weight / divisor) as usize;
            for (used, present) in reachable[..cells - weight].iter().enumerate() {
                if !present {
                    continue;
                }
                let source = used * priorities;
                let target = used + weight;
                let start = target * priorities;
                let incumbent = &mut next_scores[start..start + priorities];
                for ((sum, previous), gain) in candidate
                    .iter_mut()
                    .zip(&scores[source..source + priorities])
                    .zip(&option.score)
                {
                    // At most one i64 term per family fits in i128 on supported targets.
                    *sum = previous + i128::from(*gain);
                }
                if !next_reachable[target] || candidate.as_slice() > &*incumbent {
                    incumbent.copy_from_slice(&candidate);
                    next_reachable[target] = true;
                    record_choice(decisions, bits, target, index as u64 + 1);
                }
            }
        }
        std::mem::swap(&mut scores, &mut next_scores);
        std::mem::swap(&mut reachable, &mut next_reachable);
    }

    let mut used_capacity = 0;
    for (used, (present, score)) in reachable
        .iter()
        .zip(scores.chunks_exact(priorities))
        .enumerate()
    {
        let start = used_capacity * priorities;
        if *present && score > &scores[start..start + priorities] {
            used_capacity = used;
        }
    }
    let start = used_capacity * priorities;
    let mut score = filled(priorities, 0i64)?;
    for (output, &sum) in score.iter_mut().zip(&scores[start..start + priorities]) {
        *output = i64::try_from(sum).map_err(|_| Error::ScoreOverflow)?;
    }

    let mut remaining = used_capacity;
    let mut choices = Vec::new();
    choices
        .try_reserve_exact(active_families)
        .map_err(|_| Error::Allocation)?;
    for TraceRow {
        family,
        offset,
        bits,
    } in trace_rows.into_iter().rev()
    {
        let index = read_choice(&trace[offset..], bits, remaining);
        if index != 0 {
            let option = index - 1;
            choices.push(Choice { family, option });
            remaining -= (families[family][option].weight / divisor) as usize;
        }
    }
    debug_assert_eq!(remaining, 0);
    choices.reverse();
    Ok(Optimum {
        score,
        used_capacity: used_capacity as u32 * divisor,
        choices,
    })
}
