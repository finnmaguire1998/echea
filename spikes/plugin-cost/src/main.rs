//! Measures what it costs to run plugins in processes of their own.
//!
//! A stand-in for a plugin, which does a fixed amount of filtering, runs in the app and then
//! in separate processes that share memory with it. Nothing makes a sound, no window opens,
//! and no real plugin is loaded.
//!
//! ```text
//! cargo run --release -p plugin-cost            all of it, about 2 minutes
//! cargo run --release -p plugin-cost -- 1       one second for each line, to try it
//! ```

mod sys;

use std::fs::{self, File, OpenOptions};
use std::hint::spin_loop;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, thread};

const RATE: u64 = 48_000;
const MOST_FRAMES: usize = 256;
const MOST_PLUGINS: usize = 64;
const SIZE: usize = MOST_PLUGINS * size_of::<Slot>();
/// How long the app looks for an answer before it sleeps, as the engine's workers do.
const SPIN: u64 = 30_000;
/// Filters in one stand-in, for each side.
const FILTERS: usize = 8;

const NORMAL: u32 = 0;
const CRASH: u32 = 1;
const HANG: u32 = 2;

/// What the app shares with one plugin. All zeros at first.
#[repr(C, align(128))]
struct Slot {
    /// The number of the block to work out.
    asked: AtomicU32,
    /// Keeps what the two sides write apart, so that they do not slow each other down.
    _apart: [u32; 31],
    /// The last block that is ready.
    done: AtomicU32,
    /// 1 once the process is up.
    ready: AtomicU32,
    frames: AtomicU32,
    fault: AtomicU32,
    sound: std::cell::UnsafeCell<[[f32; MOST_FRAMES]; 2]>,
}

// SAFETY: `sound` belongs to the plugin from when `asked` changes until `done` equals it, and
// to the app the rest of the time. The other fields are atomic.
unsafe impl Sync for Slot {}

fn slots(file: &File) -> &'static [Slot] {
    let at = sys::map(file, SIZE).cast::<Slot>();
    // SAFETY: the mapping is this long, is never unmapped, starts on a page, and zeros are a
    // valid `Slot`.
    unsafe { std::slice::from_raw_parts(at, MOST_PLUGINS) }
}

#[derive(Default)]
struct Plugin([[[f32; 2]; FILTERS]; 2]);

impl Plugin {
    fn process(&mut self, sound: &mut [[f32; MOST_FRAMES]; 2], frames: usize) {
        for (side, filters) in sound.iter_mut().zip(&mut self.0) {
            for [a, b] in filters {
                for sample in &mut side[..frames] {
                    let out = 0.2 * *sample + *a;
                    *a = 0.3 * *sample + 0.5 * out + *b;
                    *b = 0.2 * *sample - 0.2 * out;
                    *sample = out + 1e-9;
                }
            }
        }
    }
}

/// A process with plugins. Each `chain` of them has one thread, which runs them in order and
/// is asked through the first one's slot. If `relay` is above 1, each plugin hands its sound
/// straight to the next one's process, until that many have had it.
fn child(path: &str, [first, count, chain, relay]: [usize; 4], period: u64) {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let slots = slots(&file);
    let app = sys::parent();
    let threads: Vec<_> = (first..first + count)
        .step_by(chain)
        .map(|at| {
            let next = (at % relay != relay - 1).then(|| &slots[at + 1]);
            thread::spawn(move || serve(&slots[at], next, chain, app, period))
        })
        .collect();
    threads
        .into_iter()
        .for_each(|thread| thread.join().unwrap());
}

fn serve(slot: &Slot, next: Option<&Slot>, chain: usize, app: i32, period: u64) {
    sys::real_time(period);
    let mut plugins: Vec<_> = (0..chain).map(|_| Plugin::default()).collect();
    let mut last = 0;
    slot.ready.store(1, Ordering::Release);
    loop {
        let asked = slot.asked.load(Ordering::Acquire);
        if asked == last {
            sys::wait(&slot.asked, last, 200_000_000);
            if sys::parent() != app {
                return;
            }
            continue;
        }
        match slot.fault.load(Ordering::Relaxed) {
            CRASH => std::process::abort(),
            HANG => loop {
                spin_loop();
                if sys::parent() != app {
                    return;
                }
            },
            _ => {}
        }
        let frames = slot.frames.load(Ordering::Relaxed) as usize;
        // SAFETY: `asked` changed, so the sound is ours until `done` is set.
        let sound = unsafe { &mut *slot.sound.get() };
        plugins
            .iter_mut()
            .for_each(|plugin| plugin.process(sound, frames));
        if let Some(next) = next {
            // SAFETY: the app asks again only once the last of the run has answered, so nobody
            // uses the next one's sound now.
            unsafe { *next.sound.get() = *sound };
            next.frames.store(frames as u32, Ordering::Relaxed);
            next.asked.store(asked, Ordering::Release);
            sys::wake(&next.asked);
        }
        last = asked;
        slot.done.store(asked, Ordering::Release);
        sys::wake(&slot.done);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    /// In the app, one after the other, with nothing to protect it.
    Inside,
    /// Asks one plugin and waits for it, then the next. As effects on one track would.
    InTurn,
    /// Asks all and then waits for all. As plugins on separate tracks would.
    Together,
    /// Asks all, and uses the sound of the block before. Never waits.
    BlockLate,
}

#[derive(Clone, Copy)]
struct Setup {
    way: Way,
    plugins: usize,
    /// How many share a process.
    share: usize,
    /// How many run on one request.
    chain: usize,
    /// How many processes hand the sound to each other before the app gets it back.
    relay: usize,
    frames: usize,
    fault: u32,
}

struct Result {
    /// How long each block kept the app's audio thread, in order. Nanoseconds.
    took: Vec<u64>,
    /// Answers that were not there in time, of plugins without a fault.
    missed: usize,
    /// Of a core.
    processor: f64,
    /// How long it took until every process could answer, in milliseconds.
    start: f64,
}

fn run(setup: Setup, seconds: u64) -> Result {
    let Setup {
        way,
        plugins,
        share,
        chain,
        relay,
        frames,
        ..
    } = setup;
    let period = frames as u64 * 1_000_000_000 / RATE;
    let path = env::temp_dir().join(format!("plugin-cost-{}", std::process::id()));
    let mut options = OpenOptions::new();
    let file = options
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    file.set_len(SIZE as u64).unwrap();
    let slots = slots(&file);

    let used = sys::processor_time();
    let began = sys::now();
    let mut children: Vec<Child> = Vec::new();
    if way != Way::Inside {
        for first in (0..plugins).step_by(share) {
            let count = share.min(plugins - first);
            let numbers = [first, count, chain, relay, period as usize];
            let numbers = numbers.map(|number| number.to_string());
            let mut command = Command::new(env::current_exe().unwrap());
            command.arg("child").arg(&path).args(numbers);
            children.push(command.spawn().unwrap());
        }
    }
    let run = chain.max(relay);
    let asks: Vec<&Slot> = slots[..plugins].iter().step_by(run).collect();
    let ends = slots[relay - 1..plugins].iter().step_by(run);
    let ends: Vec<&Slot> = ends.collect();
    if way != Way::Inside {
        while slots[..plugins]
            .iter()
            .step_by(chain)
            .any(|slot| slot.ready.load(Ordering::Acquire) == 0)
        {
            thread::yield_now();
        }
    }
    let start = (sys::now() - began) as f64 / 1e6;

    // A thread of its own, so that the next setup starts on an ordinary one.
    let blocks = (seconds * 1_000_000_000 / period) as usize;
    let (took, missed, real_time) = thread::scope(|scope| {
        scope
            .spawn(|| audio(&asks, &ends, slots, setup, blocks, period))
            .join()
            .unwrap()
    });
    if !real_time {
        eprintln!("note: no real-time scheduling here, so the slowest blocks say little");
    }
    for child in &mut children {
        child.kill().ok();
        child.wait().unwrap();
    }
    let processor = (sys::processor_time() - used) as f64 / (sys::now() - began) as f64;
    fs::remove_file(path).unwrap();
    Result {
        took,
        missed,
        processor,
        start,
    }
}

fn audio(
    asks: &[&Slot],
    ends: &[&Slot],
    slots: &[Slot],
    setup: Setup,
    blocks: usize,
    period: u64,
) -> (Vec<u64>, usize, bool) {
    let real_time = sys::real_time(period);
    let mut inside: Vec<_> = (0..setup.plugins).map(|_| Plugin::default()).collect();
    let mut dead = vec![false; asks.len()];
    let mut took = Vec::with_capacity(blocks);
    let mut missed = 0;
    let mut heard = 0.0;
    let ask = |slot: &Slot, block: u32| {
        // SAFETY: the plugin answered the last request, so the sound is ours.
        let sound = unsafe { &mut *slot.sound.get() };
        sound
            .iter_mut()
            .for_each(|side| side[..setup.frames].fill(0.1));
        slot.frames.store(setup.frames as u32, Ordering::Relaxed);
        slot.asked.store(block, Ordering::Release);
        sys::wake(&slot.asked);
    };
    let mut next = sys::now() + period;
    for block in 1..=blocks as u32 {
        sys::sleep_until(next);
        let start = sys::now();
        // After this the block would be too late.
        let limit = start + period * 3 / 4;
        if setup.fault != NORMAL && block as usize == blocks / 2 {
            asks[0].fault.store(setup.fault, Ordering::Relaxed);
        }
        let mut miss = |at: usize, dead: &mut Vec<bool>| {
            // It is left out from now on, as the app would do until someone reloads it.
            dead[at] = true;
            missed += usize::from(setup.fault == NORMAL || at > 0);
        };
        match setup.way {
            Way::Inside => {
                for (plugin, slot) in inside.iter_mut().zip(slots) {
                    // SAFETY: no process has this memory.
                    let sound = unsafe { &mut *slot.sound.get() };
                    sound
                        .iter_mut()
                        .for_each(|side| side[..setup.frames].fill(0.1));
                    plugin.process(sound, setup.frames);
                    heard += sound[0][0];
                }
            }
            Way::InTurn => {
                for (at, slot) in asks.iter().enumerate() {
                    if !dead[at] {
                        ask(slot, block);
                        match answer(ends[at], block, limit) {
                            Some(sample) => heard += sample,
                            None => miss(at, &mut dead),
                        }
                    }
                }
            }
            Way::Together => {
                let live = || asks.iter().enumerate();
                live()
                    .filter(|(at, _)| !dead[*at])
                    .for_each(|(_, slot)| ask(slot, block));
                for (at, slot) in live() {
                    if !dead[at] {
                        match answer(slot, block, limit) {
                            Some(sample) => heard += sample,
                            None => miss(at, &mut dead),
                        }
                    }
                }
            }
            Way::BlockLate => {
                for (at, slot) in asks.iter().enumerate() {
                    if dead[at] {
                        continue;
                    }
                    let asked = slot.asked.load(Ordering::Relaxed);
                    if ends[at].done.load(Ordering::Acquire) != asked {
                        miss(at, &mut dead);
                        continue;
                    }
                    // SAFETY: the plugin answered.
                    heard += unsafe { (*ends[at].sound.get())[0][0] };
                    ask(slot, block);
                }
            }
        }
        // A plugin that was only slow comes back once it has answered. One with a fault does not.
        if setup.fault == NORMAL {
            for (at, slot) in asks.iter().enumerate() {
                let asked = slot.asked.load(Ordering::Relaxed);
                dead[at] &= ends[at].done.load(Ordering::Acquire) != asked;
            }
        }
        let end = sys::now();
        took.push(end - start);
        // If a block ran over, carry on from now, as a sound card would.
        next = (next + period).max(end);
    }
    assert!(heard.is_finite());
    (took, missed, real_time)
}

/// A sample of the answer, or `None` if it does not come before `limit`.
fn answer(slot: &Slot, block: u32, limit: u64) -> Option<f32> {
    let sleep = (sys::now() + SPIN).min(limit);
    loop {
        let done = slot.done.load(Ordering::Acquire);
        if done == block {
            // SAFETY: the plugin answered, so the sound is ours.
            return Some(unsafe { (*slot.sound.get())[0][0] });
        }
        let now = sys::now();
        if now >= limit {
            return None;
        }
        if now < sleep {
            spin_loop();
        } else {
            sys::wait(&slot.done, done, limit - now);
        }
    }
}

fn report(name: &str, setup: Setup, seconds: u64) {
    let Result {
        took,
        missed,
        processor,
        start,
    } = run(setup, seconds);
    let period = setup.frames as f64 * 1e6 / RATE as f64;
    let mut sorted = took.clone();
    sorted.sort_unstable();
    let at = |part: f64| sorted[((sorted.len() - 1) as f64 * part) as usize] as f64 / 1e3;
    println!(
        "| {name} | {} | {} | {:.0} ({:.0}%) | {:.0} | {:.0} | {} of {} | {:.0}% | {start:.0} |",
        setup.plugins,
        setup.frames,
        at(0.5),
        at(0.5) / period * 100.0,
        at(0.99),
        at(1.0),
        missed,
        took.len() * setup.plugins / setup.chain.max(setup.relay),
        processor * 100.0,
    );
}

fn main() {
    let arguments: Vec<_> = env::args().skip(1).collect();
    if arguments.first().is_some_and(|first| first == "child") {
        let number = |at: usize| arguments[at].parse::<usize>().unwrap();
        child(
            &arguments[1],
            [number(2), number(3), number(4), number(5)],
            number(6) as u64,
        );
        return;
    }
    let seconds = arguments
        .first()
        .map_or(2, |seconds| seconds.parse().unwrap());
    println!(
        "| Way | Plugins | Samples in a block | App's audio thread, half the blocks: µs (share of the block) | 99%: µs | Slowest: µs | Late answers | Processor, of one core | Start: ms |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let fault = NORMAL;
    for frames in [64, 128] {
        for plugins in [1, 8, 32] {
            let own = Setup {
                way: Way::Inside,
                plugins,
                share: 1,
                chain: 1,
                relay: 1,
                frames,
                fault,
            };
            report("In the app", own, seconds);
            let in_turn = Setup {
                way: Way::InTurn,
                ..own
            };
            report("Own process, in turn", in_turn, seconds);
            report(
                "Own process, together",
                Setup {
                    way: Way::Together,
                    ..own
                },
                seconds,
            );
            let late = Setup {
                way: Way::BlockLate,
                ..own
            };
            report("Own process, a block late", late, seconds);
            if plugins > 1 {
                let share = Setup {
                    share: plugins,
                    ..late
                };
                report("One process for all, a block late", share, seconds);
                let chain = Setup {
                    share: 4,
                    chain: 4,
                    ..late
                };
                report(
                    "Four in a row share a process, a block late",
                    chain,
                    seconds,
                );
                let relay = Setup { relay: 4, ..late };
                report("Four processes in a row, a block late", relay, seconds);
            }
        }
    }
    for (fault, name) in [(CRASH, "crashes"), (HANG, "hangs")] {
        let first = Setup {
            way: Way::Together,
            plugins: 8,
            share: 1,
            chain: 1,
            relay: 1,
            frames: 128,
            fault,
        };
        report(&format!("One of them {name}, together"), first, seconds);
        let late = Setup {
            way: Way::BlockLate,
            ..first
        };
        report(&format!("One of them {name}, a block late"), late, seconds);
    }
}
