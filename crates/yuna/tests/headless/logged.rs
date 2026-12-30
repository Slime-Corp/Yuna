//! What Yuna logs of the frames that it cannot draw as asked: a line, then one every ten seconds at
//! most, however many fail.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use tracing::Dispatch;
use tracing::subscriber::{NoSubscriber, with_default};
use yuna_clock::ClockMode;
use yuna_core::Fault;

use crate::captures_out::Story;
use crate::{BLUE, RED};

/// What was logged, kept.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("the log").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// Runs `story`, whose logs it keeps: those of this thread, which is the compositor's.
    fn of(story: impl FnOnce()) -> Vec<String> {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        // While one subscriber alone is there, `tracing` asks that of the thread that first comes to a
        // line whether the line is wanted at all: another test's, which has none, would refuse it for all.
        let _another = Dispatch::new(NoSubscriber::new());
        with_default(subscriber, story);
        let bytes = log.0.lock().expect("the log").clone();
        let text = String::from_utf8(bytes).expect("text");
        text.lines().map(str::to_owned).collect()
    }
}

fn holding<'a>(lines: &'a [String], text: &str) -> Vec<&'a String> {
    lines.iter().filter(|line| line.contains(text)).collect()
}

/// Eleven frames fail, a second apart: the first is logged, then the one that comes ten seconds later,
/// with how many were not, then that the output is drawn again.
#[test]
fn an_output_that_keeps_failing_logs_a_line_every_ten_seconds() {
    let mut story = Story::new(ClockMode::Manual);
    let lines = Log::of(|| {
        story.compositor.fail_renderer(Fault::Submission);
        story.commit(BLUE);
        for _ in 0..11 {
            // Each second, the frame drawn again meets the next.
            let failed = story.failed();
            while story.failed() == failed {
                let at = story.compositor.next_deadline().expect("it is tried again");
                let wait = at.saturating_sub(story.compositor.now());
                story.compositor.advance(wait).expect("the clock moves");
            }
            story.compositor.fail_renderer(Fault::Submission);
        }
        // The last fault, then a sound frame.
        story.commit(RED);
        story.settle();
    });
    let failures = holding(&lines, "a frame could not be drawn");
    assert_eq!(failures.len(), 2, "{lines:#?}");
    assert!(
        failures[1].contains("failed_since_last_line=9"),
        "{lines:#?}"
    );
}

/// A buffer longer than the renderer draws is left out, and said so once, not at each frame.
#[test]
fn a_buffer_too_large_to_draw_is_logged() {
    let mut story = Story::new(ClockMode::Manual);
    let lines = Log::of(|| {
        for _ in 0..3 {
            story.client.attach(0, 1, 16_385, BLUE);
            story.client.commit(0);
            story.settle();
        }
    });
    let told = holding(&lines, "a buffer larger than the renderer draws");
    assert_eq!(told.len(), 1, "{lines:#?}");
    assert!(told[0].contains("height=16385"), "{lines:#?}");
}

/// An image still being encoded when the GPU is lost keeps the lost device open. The captures' task,
/// which would be the last to let it go, never has it: it would say so and end.
#[test]
fn an_image_of_a_lost_gpu_is_let_go_by_the_loop() {
    let mut story = Story::new(ClockMode::Real);
    let lines = Log::of(|| {
        story.capture().expect("a capture is taken");
        let encoded = story.captured().expect("an image");
        story.compositor.lose_gpu();
        story.paint(BLUE);
        story.compositor.take_back_capture(encoded);
        story.capture().expect("a capture is taken");
        story.captured().expect("an image");
    });
    assert_eq!(holding(&lines, "opened again").len(), 1, "{lines:#?}");
    assert!(
        holding(&lines, "captures' task ended").is_empty(),
        "{lines:#?}"
    );
}
