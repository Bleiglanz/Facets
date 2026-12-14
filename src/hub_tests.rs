//! Unit tests of `hub`.

use super::*;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn change(object: u128, container: Option<u128>) -> Change {
    Change {
        object: id(object),
        container: container.map(id),
    }
}

#[test]
fn payloads_parse() {
    let (a, b) = (id(1), id(2));
    assert_eq!(
        parse(&format!("{a} {b}")),
        Some(Change {
            object: a,
            container: Some(b)
        })
    );
    assert_eq!(
        parse(&format!("{a} ")),
        Some(Change {
            object: a,
            container: None
        })
    );
    assert_eq!(
        parse(&format!("{a}")),
        Some(Change {
            object: a,
            container: None
        })
    );
    assert_eq!(
        parse(&format!("{a}   {b}  ")),
        Some(Change {
            object: a,
            container: Some(b)
        })
    );
    // A container that is no id is no container; an object that is no id is no change.
    assert_eq!(
        parse(&format!("{a} junk")),
        Some(Change {
            object: a,
            container: None
        })
    );
    for bad in [
        "",
        " ",
        "junk",
        "junk junk",
        &format!("x{a}"),
        &format!(" {a}x {b}"),
    ] {
        assert_eq!(parse(bad), None, "{bad:?}");
    }
}

#[test]
fn scopes_are_parsed_once_each_and_capped() {
    let (a, b) = (id(1), id(2));
    assert!(parse_scopes(None).is_empty());
    assert!(parse_scopes(Some("")).is_empty());
    assert_eq!(
        parse_scopes(Some(&format!(
            "scope={a}&scope=bad&scope={a}&x=1&scope={b}&scope="
        ))),
        vec![a, b]
    );
    // Only the key "scope", only whole ids.
    assert!(
        parse_scopes(Some(&format!(
            "scopes={a}&xscope={a}&Scope={a}&scope={a}x&scope=%20{a}"
        )))
        .is_empty()
    );
    let ids: Vec<Uuid> = (1..=120).map(id).collect();
    let query = |ids: &[Uuid]| {
        ids.iter()
            .map(|i| format!("scope={i}"))
            .collect::<Vec<_>>()
            .join("&")
    };
    assert_eq!(parse_scopes(Some(&query(&ids[..99]))).len(), 99);
    assert_eq!(parse_scopes(Some(&query(&ids[..100]))), ids[..100]);
    // The first hundred count; what follows is not looked at.
    assert_eq!(parse_scopes(Some(&query(&ids))), ids[..MAX_SCOPES]);
    let mut repeated = vec![ids[0]; 300];
    repeated.extend(&ids[1..5]);
    assert_eq!(parse_scopes(Some(&query(&repeated))), ids[..5]);
    assert_eq!(MAX_SCOPES, 100);
}

#[test]
fn a_principal_id_is_a_scope_only_for_its_owner() {
    let (me, other, doc) = (id(1), id(2), id(3));
    let cases = [
        // (scope, rights on it, is a principal, allowed)
        // The subscriber's own id: the inbox, whatever the rights say.
        (me, 0, true, true),
        (me, 1, true, true),
        (me, 15, true, true),
        // Somebody else's id: never, although principals are readable.
        (other, 1, true, false),
        (other, 15, true, false),
        (other, 0, true, false),
        // Objects: with the right to read.
        (doc, 1, false, true),
        (doc, 7, false, true),
        (doc, 15, false, true),
        (doc, 0, false, false),
        // Other bits without the read bit do not open a stream.
        (doc, 2, false, false),
        (doc, 14, false, false),
    ];
    for (scope, rights, is_principal, want) in cases {
        assert_eq!(
            scope_allowed(scope, me, rights, is_principal),
            want,
            "{scope} rights {rights} principal {is_principal}"
        );
    }
}

#[test]
fn a_change_is_delivered_by_object_or_container() {
    let scopes: HashSet<Uuid> = [id(1), id(2)].into();
    let cases = [
        ("the object is watched", change(1, None), true),
        (
            "the object is watched, its container not",
            change(1, Some(9)),
            true,
        ),
        ("the container is watched", change(8, Some(2)), true),
        ("both are watched", change(1, Some(2)), true),
        ("neither", change(8, Some(9)), false),
        ("neither, no container", change(8, None), false),
    ];
    for (what, c, hit) in cases {
        assert_eq!(matches(&scopes, &c), hit, "{what}");
        let (tx, mut rx) = mpsc::channel(4);
        let got = deliver(&scopes, &c, &tx, event_data);
        assert_eq!(
            got,
            if hit {
                Delivery::Queued
            } else {
                Delivery::Skipped
            },
            "{what}"
        );
        assert_eq!(rx.try_recv().is_ok(), hit, "{what}");
    }
    assert!(!matches(&HashSet::new(), &change(1, Some(2))));
    // What the browser gets: ids only.
    assert_eq!(
        event_data(&change(1, Some(2))),
        format!("{{\"container\":\"{}\",\"object\":\"{}\"}}", id(2), id(1))
    );
    assert_eq!(
        event_data(&change(1, None)),
        format!("{{\"container\":null,\"object\":\"{}\"}}", id(1))
    );
}

#[test]
fn a_subscriber_with_a_full_queue_is_dropped_and_the_sender_does_not_wait() {
    let scopes: HashSet<Uuid> = [id(1)].into();
    let (slow, mut slow_rx) = mpsc::channel::<String>(2);
    let (fast, mut fast_rx) = mpsc::channel::<String>(2);
    let mut built = 0;
    let mut results = Vec::new();
    // Five changes; the fast subscriber reads, the slow one does not. No runtime is
    // running here: if delivering could wait, this test would not return.
    for n in 0..5 {
        let c = change(1, Some(100 + n));
        results.push(deliver(&scopes, &c, &slow, |c| {
            built += 1;
            event_data(c)
        }));
        assert_eq!(deliver(&scopes, &c, &fast, event_data), Delivery::Queued);
        assert!(fast_rx.try_recv().is_ok());
    }
    assert_eq!(
        results,
        [
            Delivery::Queued,
            Delivery::Queued,
            Delivery::Dropped,
            Delivery::Dropped,
            Delivery::Dropped
        ]
    );
    assert_eq!(built, 5);
    // What was queued before is still there, in order; nothing of the rest.
    assert!(slow_rx.try_recv().unwrap().contains(&id(100).to_string()));
    assert!(slow_rx.try_recv().unwrap().contains(&id(101).to_string()));
    assert!(slow_rx.try_recv().is_err());
    // A change outside the scopes costs a full queue nothing.
    let (full, _keep) = mpsc::channel::<String>(1);
    full.try_send(String::new()).unwrap();
    assert_eq!(
        deliver(&scopes, &change(8, None), &full, event_data),
        Delivery::Skipped
    );
    assert_eq!(
        deliver(&scopes, &change(1, None), &full, event_data),
        Delivery::Dropped
    );
    // A subscriber that went away is dropped as well.
    let (gone, rx) = mpsc::channel::<String>(1);
    drop(rx);
    assert_eq!(
        deliver(&scopes, &change(1, None), &gone, event_data),
        Delivery::Dropped
    );
}

#[test]
fn a_session_keeps_its_newest_streams() {
    let reg = Arc::new(Registry::default());
    let session = vec![1u8];
    let mut slots: Vec<Slot> = (0..MAX_STREAMS_PER_SESSION + 2)
        .map(|_| reg.register(session.clone(), Kind::Stream))
        .collect();
    assert_eq!(reg.open(&session, Kind::Stream), MAX_STREAMS_PER_SESSION);
    // The two oldest were displaced, the others were not.
    assert_eq!(slots[0].ended.try_recv(), Ok(Ended::Displaced));
    assert_eq!(slots[1].ended.try_recv(), Ok(Ended::Displaced));
    for s in &mut slots[2..] {
        assert!(s.ended.try_recv().is_err());
    }
    // Another session is not affected, and ending a stream frees its place.
    let other = reg.register(vec![2u8], Kind::Stream);
    assert_eq!((reg.open(&[2u8], Kind::Stream), reg.sessions()), (1, 2));
    drop(other);
    assert_eq!((reg.open(&[2u8], Kind::Stream), reg.sessions()), (0, 1));
    // A place that was freed is not displaced when the next stream comes.
    slots.remove(2);
    assert_eq!(
        reg.open(&session, Kind::Stream),
        MAX_STREAMS_PER_SESSION - 1
    );
    slots.push(reg.register(session.clone(), Kind::Stream));
    assert!(slots[2].ended.try_recv().is_err());
    slots.clear();
    assert_eq!((reg.open(&session, Kind::Stream), reg.sessions()), (0, 0));
    assert_eq!(MAX_STREAMS_PER_SESSION, 3);
}

#[test]
fn sockets_are_not_capped_and_do_not_displace_streams() {
    let reg = Arc::new(Registry::default());
    let session = vec![1u8];
    let mut sockets: Vec<Slot> = (0..10)
        .map(|_| reg.register(session.clone(), Kind::Socket))
        .collect();
    let mut streams: Vec<Slot> = (0..MAX_STREAMS_PER_SESSION)
        .map(|_| reg.register(session.clone(), Kind::Stream))
        .collect();
    assert_eq!(
        (
            reg.open(&session, Kind::Socket),
            reg.open(&session, Kind::Stream)
        ),
        (10, MAX_STREAMS_PER_SESSION)
    );
    for s in sockets.iter_mut().chain(streams.iter_mut()) {
        assert!(s.ended.try_recv().is_err());
    }
    // One stream more: the oldest stream goes, no socket does.
    let _newest = reg.register(session.clone(), Kind::Stream);
    assert_eq!(streams[0].ended.try_recv(), Ok(Ended::Displaced));
    for s in sockets.iter_mut() {
        assert!(s.ended.try_recv().is_err());
    }
    assert_eq!(
        (
            reg.open(&session, Kind::Socket),
            reg.open(&session, Kind::Stream)
        ),
        (10, MAX_STREAMS_PER_SESSION)
    );
}

#[test]
fn closing_a_session_ends_all_of_its_connections_and_no_others() {
    let reg = Arc::new(Registry::default());
    let (mine, same_person_other_browser, somebody_else) =
        (vec![1u8; 32], vec![2u8; 32], vec![3u8; 32]);
    let mut ended: Vec<Slot> = vec![
        reg.register(mine.clone(), Kind::Stream),
        reg.register(mine.clone(), Kind::Socket),
        reg.register(mine.clone(), Kind::Stream),
        reg.register(mine.clone(), Kind::Socket),
    ];
    let mut kept: Vec<Slot> = vec![
        reg.register(same_person_other_browser.clone(), Kind::Stream),
        reg.register(same_person_other_browser.clone(), Kind::Socket),
        reg.register(somebody_else.clone(), Kind::Stream),
    ];
    assert_eq!(reg.close_session(&mine), 4);
    for s in &mut ended {
        assert_eq!(s.ended.try_recv(), Ok(Ended::SessionOver));
    }
    for s in &mut kept {
        assert!(s.ended.try_recv().is_err());
    }
    assert_eq!(
        (
            reg.open(&mine, Kind::Stream),
            reg.open(&mine, Kind::Socket),
            reg.sessions()
        ),
        (0, 0, 2)
    );
    // Closing again, or a session nobody is connected with, ends nothing.
    assert_eq!(reg.close_session(&mine), 0);
    assert_eq!(reg.close_session(&[9u8; 32]), 0);
    // The connections' own clean-up afterwards does no harm, and the session can connect
    // again (after a new login the token, and so the key, would differ anyway).
    ended.clear();
    assert_eq!(reg.sessions(), 2);
    let mut again = reg.register(mine.clone(), Kind::Stream);
    assert!(again.ended.try_recv().is_err());
    assert_eq!(reg.close_session(&mine), 1);
    assert_eq!(again.ended.try_recv(), Ok(Ended::SessionOver));
    // A connection that already went away is skipped without an error.
    let gone = reg.register(somebody_else.clone(), Kind::Socket);
    let Slot { .. } = &gone;
    drop(gone);
    assert_eq!(reg.close_session(&somebody_else), 1);
    assert_eq!(kept[2].ended.try_recv(), Ok(Ended::SessionOver));
}

#[test]
fn the_hub_registers_through_the_same_registry() {
    let hub = crate::live::Hub::default();
    let session = vec![7u8];
    let mut stream = hub.register_stream(session.clone());
    let mut socket = hub.register_socket(session.clone());
    assert_eq!(hub.open_streams(&session), 1);
    assert_eq!(hub.close_session(&session), 2);
    assert_eq!(stream.ended.try_recv(), Ok(Ended::SessionOver));
    assert_eq!(socket.ended.try_recv(), Ok(Ended::SessionOver));
    assert_eq!(hub.open_streams(&session), 0);
    // Changes reach every subscriber of the hub.
    let mut rx = hub.subscribe();
    assert!(rx.try_recv().is_err());
}

// ---------------------------------------------------------------------------
// The log and the replay
// ---------------------------------------------------------------------------

fn within(object: u128, container: u128) -> Change {
    change(object, Some(container))
}

fn watching(ids: &[u128]) -> HashSet<Uuid> {
    ids.iter().map(|i| Uuid::from_u128(*i)).collect()
}

#[test]
fn the_log_numbers_events_from_one_and_ids_carry_the_start_up_token() {
    let mut log = Log::new(0xabc, 10);
    assert_eq!(log.last(), 0);
    assert_eq!(log.id(0), "abc-0");
    assert_eq!(log.push(within(1, 100)), 1);
    assert_eq!(log.push(within(2, 100)), 2);
    assert_eq!(log.gap(), 3);
    assert_eq!(log.last(), 3);
    assert_eq!(log.id(3), "abc-3");
}

#[test]
fn a_reconnecting_stream_gets_what_its_scopes_would_have_received_since() {
    let mut log = Log::new(7, 100);
    log.push(within(1, 100)); // 1
    log.push(within(2, 200)); // 2: another container
    log.push(within(3, 100)); // 3
    log.push(within(100, 900)); // 4: the container itself changed
    log.push(within(5, 100)); // 5
    let scopes = watching(&[100]);
    // From the start: everything in the container, and the container itself, in order.
    assert_eq!(
        log.since("7-0", &scopes),
        Replay::Changes(vec![
            (1, within(1, 100)),
            (3, within(3, 100)),
            (4, within(100, 900)),
            (5, within(5, 100))
        ])
    );
    // After the third: the two that followed.
    assert_eq!(
        log.since("7-3", &scopes),
        Replay::Changes(vec![(4, within(100, 900)), (5, within(5, 100))])
    );
    // Other scopes, other events; the scopes are the ones of the new stream.
    assert_eq!(
        log.since("7-0", &watching(&[200])),
        Replay::Changes(vec![(2, within(2, 200))])
    );
    assert_eq!(log.since("7-0", &watching(&[555])), Replay::Changes(vec![]));
    // Nothing missed.
    assert_eq!(log.since("7-5", &scopes), Replay::Changes(vec![]));
    assert_eq!(log.since(" 7-5 ", &scopes), Replay::Changes(vec![]));
}

#[test]
fn an_id_the_log_cannot_answer_for_means_resync() {
    let mut log = Log::new(0x7, 3);
    let scopes = watching(&[100]);
    // An empty log answers for its own beginning only.
    assert_eq!(log.since("7-0", &scopes), Replay::Changes(vec![]));
    for i in 1..=5 {
        log.push(within(i, 100));
    }
    // The log holds 3, 4 and 5. Whoever saw 2 gets all three; whoever saw 1 missed 2.
    assert_eq!(
        log.since("7-2", &scopes),
        Replay::Changes(vec![
            (3, within(3, 100)),
            (4, within(4, 100)),
            (5, within(5, 100))
        ])
    );
    assert_eq!(log.since("7-1", &scopes), Replay::Resync);
    assert_eq!(log.since("7-0", &scopes), Replay::Resync);
    // Another start of the server, an id from the future, and things that are no ids.
    assert_eq!(log.since("8-4", &scopes), Replay::Resync);
    assert_eq!(log.since("7-6", &scopes), Replay::Resync);
    for bad in ["", "7", "7-", "-4", "7-x", "zz-4", "7-4-1", "7--4"] {
        assert_eq!(log.since(bad, &scopes), Replay::Resync, "{bad:?}");
    }
}

#[test]
fn an_interruption_between_then_and_now_means_resync() {
    let mut log = Log::new(1, 100);
    let scopes = watching(&[100]);
    log.push(within(1, 100)); // 1
    log.gap(); // 2
    log.push(within(3, 100)); // 3
    assert_eq!(log.since("1-0", &scopes), Replay::Resync);
    assert_eq!(log.since("1-1", &scopes), Replay::Resync);
    // Whoever saw the mark, or anything after it, is behind the interruption.
    assert_eq!(
        log.since("1-2", &scopes),
        Replay::Changes(vec![(3, within(3, 100))])
    );
    assert_eq!(log.since("1-3", &scopes), Replay::Changes(vec![]));
    // Also for scopes that nothing happened in: nobody knows what was missed.
    assert_eq!(log.since("1-1", &watching(&[555])), Replay::Resync);
}

#[test]
fn more_than_a_stream_should_be_sent_again_means_resync() {
    let mut log = Log::new(1, LOG_SIZE);
    let scopes = watching(&[100]);
    for i in 0..REPLAY_MAX as u128 {
        log.push(within(i + 1000, 100));
        log.push(within(i + 1000, 200));
    }
    assert!(matches!(log.since("1-0", &scopes), Replay::Changes(v) if v.len() == REPLAY_MAX));
    log.push(within(9999, 100));
    assert_eq!(log.since("1-0", &scopes), Replay::Resync);
    // From a little later it fits again.
    assert!(matches!(log.since("1-2", &scopes), Replay::Changes(v) if v.len() == REPLAY_MAX));
}

#[test]
fn the_log_keeps_its_size() {
    let mut log = Log::new(1, 0);
    log.push(within(1, 100));
    log.push(within(2, 100));
    // A log of one entry: the newest.
    assert_eq!(
        log.since("1-1", &watching(&[100])),
        Replay::Changes(vec![(2, within(2, 100))])
    );
    assert_eq!(log.since("1-0", &watching(&[100])), Replay::Resync);
}

#[test]
fn the_last_id_of_a_query_string() {
    assert_eq!(parse_last(Some("scope=a&last=7-12&scope=b")), Some("7-12"));
    assert_eq!(parse_last(Some("last=abc-1")), Some("abc-1"));
    assert_eq!(parse_last(Some("scope=a")), None);
    assert_eq!(parse_last(Some("last=")), None);
    assert_eq!(parse_last(None), None);
    let long = format!("last={}", "1".repeat(65));
    assert_eq!(parse_last(Some(&long)), None);
}

#[test]
fn the_hub_hands_out_each_event_once_either_from_the_log_or_live() {
    let hub = crate::live::Hub::default();
    let scopes = watching(&[100]);
    // A first stream learns where the hub stands.
    let first = hub.subscribe_since(None, &scopes);
    assert!(first.replay.is_none());
    hub.publish(within(1, 100));
    hub.publish(within(2, 200));
    hub.publish(within(3, 100));
    // It comes back having seen nothing since: the two of its scope, then live from there.
    let mut again = hub.subscribe_since(Some(&first.now), &scopes);
    let Some(Replay::Changes(missed)) = again.replay else {
        panic!("no replay")
    };
    assert_eq!(
        missed.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
        [within(1, 100), within(3, 100)]
    );
    assert_eq!(again.now, hub.event_id(3));
    assert!(again.rx.try_recv().is_err(), "nothing twice");
    hub.publish(within(4, 100));
    assert_eq!(
        again.rx.try_recv(),
        Ok(Sent::Change {
            n: 4,
            change: within(4, 100)
        })
    );
    // An interruption reaches the open streams and marks the log.
    hub.interrupted();
    assert_eq!(again.rx.try_recv(), Ok(Sent::Resync { n: 5 }));
    assert_eq!(
        hub.subscribe_since(Some(&again.now), &scopes).replay,
        Some(Replay::Resync)
    );
    let after = hub.subscribe_since(Some(&hub.event_id(5)), &scopes);
    assert_eq!(after.replay, Some(Replay::Changes(vec![])));
    // An id of another start of the server.
    assert_eq!(
        hub.subscribe_since(Some("1-1"), &scopes).replay,
        Some(Replay::Resync)
    );
}

#[test]
fn the_registry_names_the_sessions_that_hold_a_connection() {
    let reg = Arc::new(Registry::default());
    assert!(reg.session_keys().is_empty());
    let a = reg.register(vec![1u8; 32], Kind::Stream);
    let _b = reg.register(vec![2u8; 32], Kind::Socket);
    let mut keys = reg.session_keys();
    keys.sort();
    assert_eq!(keys, [vec![1u8; 32], vec![2u8; 32]]);
    drop(a);
    assert_eq!(reg.session_keys(), [vec![2u8; 32]]);
}

#[test]
fn a_change_is_screened_by_what_the_subscriber_can_read_now() {
    let id = |n: u128| Uuid::from_u128(n);
    let (own, space, page, hidden, other) = (id(1), id(2), id(3), id(4), id(5));
    let change = |object, container| Change { object, container };
    let all = |_: Uuid| true;
    let none_of = |hide: &'static [u128]| move |x: Uuid| !hide.contains(&x.as_u128());

    // Readable object in a readable, watched container: as it is.
    let mut scopes = HashSet::from([space, own]);
    assert_eq!(
        screen(&mut scopes, own, &change(page, Some(space)), all),
        [change(page, Some(space))]
    );
    // A child the subscriber cannot read is not named: the container changed, no more.
    assert_eq!(
        screen(
            &mut scopes,
            own,
            &change(hidden, Some(space)),
            none_of(&[4])
        ),
        [change(space, None)]
    );
    assert!(scopes.contains(&space));
    // The watched object itself, in a container that cannot be read: without the container.
    let mut on_page = HashSet::from([page]);
    assert_eq!(
        screen(&mut on_page, own, &change(page, Some(other)), none_of(&[5])),
        [change(page, None)]
    );
    // A scope that can no longer be read: one last event naming it alone, then nothing.
    assert_eq!(
        screen(&mut scopes, own, &change(page, Some(space)), none_of(&[2])),
        [change(space, None)]
    );
    assert!(!scopes.contains(&space));
    assert_eq!(
        screen(&mut scopes, own, &change(page, Some(space)), all),
        []
    );
    // The watched object itself became unreadable: the same, once.
    let mut on_page = HashSet::from([page]);
    assert_eq!(
        screen(&mut on_page, own, &change(page, Some(space)), none_of(&[3])),
        [change(page, None)]
    );
    assert!(on_page.is_empty());
    // Object and container both watched and both gone: each named once, alone.
    let mut both = HashSet::from([page, space]);
    assert_eq!(
        screen(&mut both, own, &change(page, Some(space)), none_of(&[2, 3])),
        [change(page, None), change(space, None)]
    );
    assert!(both.is_empty());
    // The subscriber's own id is theirs whatever the database says about reading it.
    let mut inbox = HashSet::from([own]);
    assert_eq!(
        screen(&mut inbox, own, &change(own, None), none_of(&[1])),
        [change(own, None)]
    );
    assert!(to_check(own, &change(own, None)).is_empty());
    assert_eq!(to_check(own, &change(page, Some(space))), [page, space]);
    assert_eq!(to_check(own, &change(page, Some(own))), [page]);
}
