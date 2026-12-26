//! The door for other agents, with a real pipe.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use alibi_agents::door::{Call, Door, Reply, ask_once};

fn place(name: &str) -> PathBuf {
    PathBuf::from(format!("C:/alibi-test/{name}-{}", std::process::id()))
}

#[test]
fn a_visitor_is_heard_and_answered_with_who_it_is() {
    let data = place("heard");
    let door = Door::open(&data).unwrap();
    // The same history has one door.
    assert!(Door::open(&data).is_err());
    let asks: Vec<_> = (0..5)
        .map(|n| {
            let data = data.clone();
            std::thread::spawn(move || ask_once(&data, "tester", Call::Agent(n)))
        })
        .collect();
    for _ in 0..5 {
        let knock = door.knocks().recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(knock.process, std::process::id());
        assert_eq!(knock.client, "tester");
        let Call::Agent(n) = knock.call else {
            panic!("{knock:?}")
        };
        // Longer than what fits in the pipe at once.
        knock.answer(Ok(Reply::from(format!("{n}").repeat(300_000))));
    }
    for (n, ask) in asks.into_iter().enumerate() {
        assert_eq!(ask.join().unwrap().unwrap().text.len(), 300_000, "{n}");
    }
}

#[test]
fn a_refusal_and_a_closed_door_are_said_at_once() {
    let data = place("closed");
    let start = Instant::now();
    let closed = ask_once(&data, "tester", Call::Overview).unwrap_err();
    assert!(closed.contains("has not let other agents in"), "{closed}");
    let door = Door::open(&data).unwrap();
    let asking = {
        let data = data.clone();
        std::thread::spawn(move || ask_once(&data, "tester", Call::Stop(1)))
    };
    let knock = door.knocks().recv_timeout(Duration::from_secs(5)).unwrap();
    knock.answer(Err("Not yours".into()));
    assert_eq!(asking.join().unwrap(), Err("Not yours".into()));
    // One who is inside when the door closes does not wait for ever.
    let asking = {
        let data = data.clone();
        std::thread::spawn(move || ask_once(&data, "tester", Call::News(None)))
    };
    let _held = door.knocks().recv_timeout(Duration::from_secs(5)).unwrap();
    drop(door);
    assert!(asking.join().unwrap().is_err());
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn one_program_cannot_fill_the_door_and_one_that_leaves_is_noticed() {
    let data = place("crowd");
    let door = Door::open(&data).unwrap();
    let asks: Vec<_> = (0..12)
        .map(|_| {
            let data = data.clone();
            std::thread::spawn(move || ask_once(&data, "tester", Call::News(None)))
        })
        .collect();
    let wait = Duration::from_secs(5);
    let held: Vec<_> = (0..8)
        .map(|_| door.knocks().recv_timeout(wait).unwrap())
        .collect();
    assert!(
        door.knocks()
            .recv_timeout(Duration::from_millis(700))
            .is_err()
    );
    assert!(held.iter().all(|k| !k.is_gone()));
    held.into_iter()
        .for_each(|k| k.answer(Ok(Reply::default())));
    let answers: Vec<_> = asks.into_iter().map(|a| a.join().unwrap()).collect();
    assert_eq!(answers.iter().filter(|a| a.is_ok()).count(), 8);
    let said = |a: &&Result<Reply, String>| a.as_ref().is_err_and(|e| e.contains("too many"));
    assert_eq!(answers.iter().filter(said).count(), 4);
}
