//! Writes a large history, to measure how the app starts and moves with it:
//! `cargo run -p alibi-store --example fill -- FOLDER AGENTS EVENTS`

use alibi_core::*;
use alibi_sim::Simulator;
use alibi_store::Store;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, agents, events] = &args[..] else {
        panic!("FOLDER AGENTS EVENTS")
    };
    let (agents, events): (usize, i64) = (agents.parse().unwrap(), events.parse().unwrap());
    let store = Store::open(dir.as_ref()).unwrap();
    let to = now();
    let mut changes = Simulator::new(7).history(agents, to);
    let mut world = World::default();
    changes.iter().cloned().for_each(|c| world.apply(c));
    let each = events / world.agents.len() as i64;
    for agent in world.agents.values() {
        let from = agent.started_at - each * 4_000;
        for i in 0..each {
            changes.push(Change::Event(Event {
                id: new_id(),
                agent_id: agent.id,
                at: from + i * 4_000,
                duration_ms: 2_500,
                kind: [EventKind::Read, EventKind::Edit, EventKind::Run][i as usize % 3],
                tool: "Read".into(),
                path: Some(format!("src/part{}/file.rs", i % 50).into()),
                summary: format!("Read src/part{}/file.rs", i % 50).into(),
            }));
        }
    }
    for part in changes.chunks(20_000) {
        store.record_all(part).unwrap();
    }
    println!("{} changes", changes.len());
}
