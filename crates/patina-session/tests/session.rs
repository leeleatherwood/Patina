//! The session's rules, end to end.

use std::sync::atomic::{AtomicU64, Ordering};

use patina_session::*;

fn clock() -> impl FnMut() -> u64 + Send + 'static {
    static T: AtomicU64 = AtomicU64::new(1_000);
    || T.fetch_add(10, Ordering::Relaxed)
}

/// A 3 x 4 spark table (load rows x rpm columns) and a 1-D shift table.
fn session() -> Session {
    let mut s = Session::with_clock(clock());
    s.load_table(
        Table::new(
            "spark",
            "Spark advance",
            "deg",
            Axis::new("rpm", "rpm", &[1000.0, 2000.0, 3000.0, 4000.0]),
            Some(Axis::new("load", "kPa", &[40.0, 60.0, 80.0])),
            vec![
                30.0, 32.0, 34.0, 36.0, //
                24.0, 26.0, 28.0, 30.0, //
                18.0, 20.0, 22.0, 24.0,
            ],
        )
        .limits(-10.0, 45.0),
    )
    .unwrap();
    s.load_table(
        Table::new("upshift_34", "3-4 upshift", "rpm", Axis::new("pedal", "%", &[0.0, 50.0, 100.0]), None, vec![1800.0, 3500.0, 5600.0]).limits(1000.0, 6000.0),
    )
    .unwrap();
    s
}

fn gui(s: &mut Session) -> ClientId {
    s.connect(ClientKind::Gui, "GUI").unwrap()
}

fn ai(s: &mut Session) -> ClientId {
    s.connect(ClientKind::Ai, "Claude Code").unwrap()
}

#[test]
fn operations() {
    let mut s = session();
    let h = gui(&mut s);
    let all = s.table("spark").unwrap().all();

    s.edit(h, Edit::new("spark", Cells::rect(0, 0, 1, 2), Op::Add { delta: 1.5 })).unwrap();
    assert_eq!(s.table("spark").unwrap().read(Cells::rect(0, 0, 1, 2)), [31.5, 33.5]);

    s.edit(h, Edit::new("upshift_34", Cells::cell(0, 1), Op::Scale { factor: 1.1 })).unwrap();
    assert!((s.table("upshift_34").unwrap().get(0, 1) - 3850.0).abs() < 1e-9);

    // Interpolate row 1 between 1000 rpm (24) and 4000 rpm (36 after the fill).
    s.edit(h, Edit::new("spark", Cells::cell(1, 3), Op::Fill { value: 36.0 })).unwrap();
    s.edit(h, Edit::new("spark", Cells::rect(1, 0, 1, 4), Op::Interpolate { direction: Direction::Horizontal })).unwrap();
    assert_eq!(s.table("spark").unwrap().read(Cells::rect(1, 0, 1, 4)), [24.0, 28.0, 32.0, 36.0]);

    // Vertical, by load breakpoints: column 0 between 31.5 (40 kPa) and 18 (80 kPa).
    s.edit(h, Edit::new("spark", Cells::rect(0, 0, 3, 1), Op::Interpolate { direction: Direction::Vertical })).unwrap();
    assert!((s.table("spark").unwrap().get(1, 0) - 24.75).abs() < 1e-9);

    // Smooth a spike: neighbours pull it down.
    s.edit(h, Edit::new("spark", Cells::cell(1, 1), Op::Fill { value: 44.0 })).unwrap();
    s.edit(h, Edit::new("spark", Cells::cell(1, 1), Op::Smooth { passes: 1 })).unwrap();
    let v = s.table("spark").unwrap().get(1, 1);
    assert!(v < 33.0 && v > 25.0, "smoothed to {v}");

    // Set needs one value per cell.
    let err = s.edit(h, Edit::new("spark", all, Op::Set { values: vec![1.0; 3] })).unwrap_err();
    assert!(matches!(err, SessionError::Invalid(_)), "{err}");
}

#[test]
fn values_outside_limits_are_refused_not_clamped() {
    let mut s = session();
    let h = gui(&mut s);
    let before = s.table("spark").unwrap().clone();
    let err = s.edit(h, Edit::new("spark", Cells::rect(0, 0, 1, 4), Op::Add { delta: 10.0 })).unwrap_err();
    assert!(err.to_string().contains("outside the limits"), "{err}");
    assert_eq!(s.table("spark").unwrap(), &before, "nothing changed");
    let err = s.edit(h, Edit::new("spark", Cells::rect(2, 2, 2, 2), Op::Add { delta: 1.0 })).unwrap_err();
    assert!(err.to_string().contains("outside spark"), "{err}");
}

#[test]
fn edits_snap_to_what_the_controller_can_store() {
    let mut s = Session::with_clock(clock());
    let mut t = Table::new("ign", "Spark", "deg", Axis::new("rpm", "rpm", &[1000.0, 2000.0]), None, vec![10.0, 12.5]).limits(-20.0, 60.0);
    // One raw step is 0.5 degrees, counted from -20.
    t.grid = Some(Grid::linear(0.5, -20.0));
    s.load_table(t).unwrap();
    let h = gui(&mut s);
    s.edit(h, Edit::new("ign", Cells::rect(0, 0, 1, 2), Op::Add { delta: 0.3 })).unwrap();
    assert_eq!(s.table("ign").unwrap().values, vec![10.5, 13.0], "10.3 → 10.5, 12.8 → 13.0");
    s.edit(h, Edit::new("ign", Cells::cell(0, 0), Op::Fill { value: 3.2 })).unwrap();
    assert_eq!(s.table("ign").unwrap().get(0, 0), 3.0);
}

#[test]
fn replaying_the_log_rebuilds_the_state_exactly() {
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    s.edit(a, Edit::new("spark", Cells::rect(0, 0, 2, 2), Op::Scale { factor: 0.97 }).because("knock at low rpm")).unwrap();
    s.select(h, Some(Place::table("spark", Some(Cells::cell(1, 1))))).unwrap();
    s.focus(a, Place::table("upshift_34", None)).unwrap();
    let p = s
        .propose(
            a,
            NewProposal {
                title: "Later 3-4 at full pedal".into(),
                rationale: "flare at 5600".into(),
                edits: vec![("upshift_34".into(), Cells::cell(0, 2), Op::Add { delta: 200.0 })],
                ..Default::default()
            },
        )
        .unwrap();
    s.decide(h, p, Decision::Accept { edits: vec![] }).unwrap();
    s.undo(a).unwrap();
    s.note(h, Place::view("log:drive-1"), "surge on the 2-3").unwrap();
    let w = s.prepare_write(a, "ecm", "spark trim", "no knock in the next log").unwrap();
    let shown = ShownWrite::of(&s.state().writes[&w]);
    s.execute_write(w, &shown).unwrap();

    let replayed = State::replay(s.events()).unwrap();
    assert_eq!(&replayed, s.state());

    // And through the JSON Lines journal.
    let text = to_jsonl(s.events());
    let events = from_jsonl(&text).unwrap();
    assert_eq!(events, s.events());
    assert_eq!(&State::replay(&events).unwrap(), s.state());
    assert!(text.lines().all(|l| l.starts_with("{\"seq\":")));
}

#[test]
fn a_log_with_a_gap_is_refused() {
    let mut s = session();
    let h = gui(&mut s);
    s.edit(h, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 1.0 })).unwrap();
    let mut events = s.events().to_vec();
    events.remove(2);
    assert!(State::replay(&events).unwrap_err().contains("gap"));
}

#[test]
fn resuming_disconnects_old_clients_and_continues() {
    let mut s = session();
    let (h, _a) = (gui(&mut s), ai(&mut s));
    s.edit(h, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 1.0 })).unwrap();
    let last = s.state().last_seq;

    let mut r = Session::resume(from_jsonl(&to_jsonl(s.events())).unwrap(), clock()).unwrap();
    assert_eq!(r.state().last_seq, last + 2, "two disconnects recorded");
    assert!(r.state().clients.values().filter(|c| c.connected).count() == 1, "only the engine");
    assert!(matches!(r.edit(h, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 1.0 })), Err(SessionError::NoClient(_))));
    let h2 = gui(&mut r);
    assert!(h2.0 > h.0, "ids are not reused");
    assert_eq!(r.table("spark").unwrap().get(0, 0), 31.0);
}

#[test]
fn undo_redo_and_conflicts() {
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    let e1 = s.edit(a, Edit::new("spark", Cells::rect(0, 0, 1, 2), Op::Add { delta: 2.0 }).because("test")).unwrap();
    // A person edits an overlapping cell afterwards: undoing e1 would overwrite it.
    let e2 = s.edit(h, Edit::new("spark", Cells::cell(0, 1), Op::Fill { value: 40.0 })).unwrap();
    let err = s.revert(a, e1, "").unwrap_err();
    assert!(matches!(err, SessionError::Conflict(_)));
    assert!(err.to_string().contains(&e2.to_string()), "names the later change: {err}");

    // Undo the person's change, then the AI's; redo brings the AI's back.
    s.undo(h).unwrap();
    s.undo(a).unwrap();
    assert_eq!(s.table("spark").unwrap().read(Cells::rect(0, 0, 1, 2)), [30.0, 32.0]);
    assert!(s.undo(a).is_err(), "nothing left to undo: undo does not undo itself");
    s.redo(a).unwrap();
    assert_eq!(s.table("spark").unwrap().read(Cells::rect(0, 0, 1, 2)), [32.0, 34.0]);
    assert!(s.redo(a).is_err(), "nothing left to redo");
    assert!(s.revert(a, e1, "").unwrap_err().to_string().contains("already undone"));
    // And the redone change can be undone again.
    s.undo(a).unwrap();
    assert_eq!(s.table("spark").unwrap().read(Cells::rect(0, 0, 1, 2)), [30.0, 32.0]);
}

#[test]
fn undo_steps_back_and_redo_steps_forward() {
    let mut s = session();
    let h = gui(&mut s);
    let v = |s: &Session| s.table("spark").unwrap().get(0, 0);
    let start = v(&s);
    for d in [1.0, 2.0, 3.0] {
        s.edit(h, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: d })).unwrap();
    }
    assert_eq!(v(&s), start + 6.0);
    s.undo(h).unwrap();
    s.undo(h).unwrap();
    assert_eq!(v(&s), start + 1.0, "two steps back");
    s.redo(h).unwrap();
    assert_eq!(v(&s), start + 3.0, "one step forward");
    // A new change ends the redo history.
    s.edit(h, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 10.0 })).unwrap();
    assert!(s.redo(h).is_err());
    s.undo(h).unwrap();
    s.undo(h).unwrap();
    s.undo(h).unwrap();
    assert_eq!(v(&s), start);
    assert!(s.undo(h).is_err());
    assert_eq!(&State::replay(s.events()).unwrap(), s.state());
}

#[test]
fn ai_and_script_edits_must_say_why() {
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    let script = s.connect(ClientKind::Script, "patina cli").unwrap();
    let edit = || Edit::new("spark", Cells::cell(2, 3), Op::Add { delta: -1.0 });
    for c in [a, script] {
        assert!(matches!(s.edit(c, edit()), Err(SessionError::Invalid(_))), "no rationale");
        s.edit(c, edit().because("knock count 3 at 4000/80")).unwrap();
    }
    s.edit(h, edit()).unwrap(); // a person needs no rationale
}

#[test]
fn proposals_are_accepted_in_whole_or_part() {
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    let p = s
        .propose(
            a,
            NewProposal {
                title: "Lean at 3000-4000 rpm".into(),
                rationale: "AFR error +6 to +9 % in 3 logs".into(),
                evidence: vec!["log:drive-1".into(), "log:drive-2".into()],
                prediction: Some("AFR error under 2 % in these cells".into()),
                edits: vec![
                    ("spark".into(), Cells::rect(0, 2, 2, 2), Op::Scale { factor: 1.04 }),
                    ("upshift_34".into(), Cells::cell(0, 0), Op::Add { delta: 100.0 }),
                    ("spark".into(), Cells::rect(0, 2, 1, 1), Op::Add { delta: 0.5 }),
                ],
            },
        )
        .unwrap();
    // Previews chain: the third edit sees the first.
    let prop = &s.state().proposals[&p];
    assert!((prop.edits[2].preview.before[0] - 34.0 * 1.04).abs() < 1e-9);
    assert_eq!(s.table("spark").unwrap().get(0, 2), 34.0, "nothing applied yet");

    assert!(matches!(s.decide(h, p, Decision::Accept { edits: vec![7] }), Err(SessionError::Invalid(_))));

    let applied = s.decide(h, p, Decision::Accept { edits: vec![2, 0] }).unwrap();
    assert_eq!(applied.len(), 2);
    let st = s.state();
    assert_eq!(st.proposals[&p].status, ProposalStatus::PartlyAccepted);
    assert_eq!(st.proposals[&p].applied, applied);
    for c in &applied {
        let r = &st.changes[c];
        assert_eq!(r.proposal, Some(p));
        assert_eq!(r.client, h, "applied by whoever accepted");
        assert_eq!(r.prediction.as_deref(), Some("AFR error under 2 % in these cells"));
    }
    assert!((s.table("spark").unwrap().get(0, 2) - (34.0 * 1.04 + 0.5)).abs() < 1e-9);
    assert_eq!(s.table("upshift_34").unwrap().get(0, 0), 1800.0, "edit 1 not taken");
    assert!(s.decide(h, p, Decision::Reject { reason: "x".into() }).is_err(), "decided once");
}

#[test]
fn a_proposal_that_no_longer_fits_is_refused_whole() {
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    let p = s
        .propose(
            a,
            NewProposal {
                title: "More timing".into(),
                rationale: "no knock".into(),
                edits: vec![("spark".into(), Cells::cell(0, 0), Op::Add { delta: 1.0 }), ("spark".into(), Cells::cell(0, 3), Op::Add { delta: 8.0 })],
                ..Default::default()
            },
        )
        .unwrap();
    // Meanwhile a person raises that cell; +8 would now pass the 45 deg limit.
    s.edit(h, Edit::new("spark", Cells::cell(0, 3), Op::Fill { value: 40.0 })).unwrap();
    let before = s.table("spark").unwrap().clone();
    let err = s.decide(h, p, Decision::Accept { edits: vec![] }).unwrap_err();
    assert!(matches!(err, SessionError::Conflict(_)), "{err}");
    assert_eq!(s.table("spark").unwrap(), &before, "edit 0 not applied either");
    assert_eq!(s.state().proposals[&p].status, ProposalStatus::Pending);
    s.withdraw(a, p).unwrap();
    assert_eq!(s.state().proposals[&p].status, ProposalStatus::Withdrawn);
}

#[test]
fn a_write_executes_once_with_exactly_the_planned_fields() {
    let mut s = session();
    let a = ai(&mut s);
    s.edit(a, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 1.0 }).because("more timing")).unwrap();
    assert!(s.prepare_write(a, "ecm", "x", " ").is_err(), "no write without a prediction");
    let w = s.prepare_write(a, "ecm", "spark +1 at idle", "idle stays at 650 rpm, no knock").unwrap();
    let shown = ShownWrite::of(&s.state().writes[&w]);
    assert_eq!(s.state().writes[&w].status, WriteStatus::Prepared);

    // The permission prompt showed these fields; a call carrying anything else is refused.
    for tamper in [
        ShownWrite { target: "tcu".into(), ..shown.clone() },
        ShownWrite { summary: "harmless".into(), ..shown.clone() },
        ShownWrite { prediction: "".into(), ..shown.clone() },
        ShownWrite { content_hash: "0000000000000000".into(), ..shown.clone() },
    ] {
        let err = s.execute_write(w, &tamper).unwrap_err();
        assert!(err.to_string().contains("does not match"), "{err}");
    }
    s.execute_write(w, &shown).unwrap();
    assert_eq!(s.state().writes[&w].status, WriteStatus::Executed);
    assert!(s.execute_write(w, &shown).is_err(), "a plan executes once");
}

#[test]
fn any_change_to_the_draft_voids_a_prepared_write() {
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    let w = s.prepare_write(a, "ecm", "spark trim", "no knock").unwrap();
    let shown = ShownWrite::of(&s.state().writes[&w]);
    s.edit(h, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 0.5 })).unwrap();
    assert_eq!(s.state().writes[&w].status, WriteStatus::Invalidated);
    assert!(s.execute_write(w, &shown).is_err());

    // Undoing the change does not revive it: the AI prepares a new plan.
    s.undo(h).unwrap();
    assert!(s.execute_write(w, &shown).is_err());
    let w2 = s.prepare_write(a, "ecm", "spark trim", "no knock").unwrap();
    assert_eq!(s.state().writes[&w2].content_hash, shown.content_hash, "same draft again");
    s.execute_write(w2, &ShownWrite::of(&s.state().writes[&w2])).unwrap();
}

#[test]
fn the_ai_reads_the_persons_selection_and_the_gui_sees_the_ai_focus() {
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    assert!(s.state().human_selection().is_none());

    // The AI's own selection is not "the person's selection".
    s.select(a, Some(Place::table("spark", Some(Cells::cell(0, 0))))).unwrap();
    assert!(s.state().human_selection().is_none());

    let sel = Place::table("spark", Some(Cells::rect(1, 1, 2, 2)));
    s.select(h, Some(sel.clone())).unwrap();
    assert_eq!(s.state().human_selection(), Some(&sel));

    s.focus(a, Place::table("upshift_34", Some(Cells::cell(0, 2)))).unwrap();
    assert_eq!(s.state().clients[&a].focus.as_ref().and_then(|p| p.table_id()), Some("upshift_34"));
    assert!(s.focus(a, Place::table("nope", None)).is_err());
    assert!(s.select(h, Some(Place::table("spark", Some(Cells::cell(9, 9))))).is_err());

    s.disconnect(h).unwrap();
    assert!(s.state().human_selection().is_none(), "a closed window selects nothing");
}

#[test]
fn subscribers_see_every_event_in_order() {
    let mut s = session();
    let rx = s.subscribe();
    let (h, a) = (gui(&mut s), ai(&mut s));
    s.edit(a, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 1.0 }).because("x")).unwrap();
    s.focus(a, Place::table("spark", Some(Cells::cell(0, 0)))).unwrap();
    s.select(h, None).unwrap();
    let got: Vec<Event> = rx.try_iter().collect();
    assert_eq!(got.len(), 5);
    assert_eq!(got, s.events_since(s.state().last_seq - 5));
    assert!(matches!(got[2].kind, EventKind::Edited { .. }));
    assert_eq!(got[2].client, a);
    drop(rx);
    s.select(h, None).unwrap(); // a dropped subscriber is simply forgotten
}

#[test]
fn clients_cannot_pose_as_the_engine() {
    let mut s = session();
    assert!(s.connect(ClientKind::Engine, "me").is_err());
    assert!(s.disconnect(ClientId::ENGINE).is_err());
    assert!(matches!(s.edit(ClientId(42), Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 1.0 })), Err(SessionError::NoClient(_))));
}

#[test]
fn tables_are_validated_on_load() {
    let mut s = session();
    let bad = |values: Vec<f64>, x: &[f64]| Table::new("t", "t", "", Axis::new("x", "", x), None, values).limits(0.0, 10.0);
    assert!(s.load_table(bad(vec![1.0, 2.0], &[0.0, 1.0, 2.0])).is_err(), "count");
    assert!(s.load_table(bad(vec![1.0, 2.0], &[1.0, 1.0])).is_err(), "axis order");
    assert!(s.load_table(bad(vec![1.0, 20.0], &[0.0, 1.0])).is_err(), "limits");
    assert!(s.load_table(bad(vec![1.0, f64::NAN], &[0.0, 1.0])).is_err(), "NaN");
    s.load_table(bad(vec![1.0, 2.0], &[0.0, 1.0])).unwrap();
    assert!(s.load_table(bad(vec![1.0, 2.0], &[0.0, 1.0])).is_err(), "duplicate id");
}

#[test]
fn diagnostic_actions_are_recorded_and_replay_to_the_same_state() {
    let mut s = session();
    let ai = s.connect(ClientKind::Ai, "claude").unwrap();
    let uri = "slcan:COM5?bitrate=500k&mode=normal";
    s.record_diagnostic(ai, DiagnosticAction::Connect, uri, "SLCAN COM5", true).unwrap();
    s.record_diagnostic(ai, DiagnosticAction::ClearCodes, uri, "cleared P0171", true).unwrap();
    // The engine records for a client that has gone; an unknown client is refused.
    s.record_diagnostic(ClientId::ENGINE, DiagnosticAction::Disconnect, uri, "", true).unwrap();
    assert!(s.record_diagnostic(ClientId(99), DiagnosticAction::Connect, uri, "", true).is_err());

    let text = to_jsonl(s.events());
    assert!(text.contains(r#""type":"diagnostic","action":"clear_codes""#), "{text}");
    // Replay keeps every diagnostic event (resume then closes clients left connected).
    let r = Session::resume(from_jsonl(&text).unwrap(), clock()).unwrap();
    assert_eq!(&r.events()[..s.events().len()], s.events());
    assert_eq!(r.state().tables, s.state().tables);
}

#[test]
fn an_image_write_is_bound_to_its_image_controller_channel_and_backup() {
    use patina_session::ImageWrite;
    let mut s = session();
    let (h, a) = (gui(&mut s), ai(&mut s));
    let sha = "ab".repeat(32);
    let image = ImageWrite {
        controller: "nissan-ecm-vk56de-armada-2011".into(),
        method: "nissan-ncs-can".into(),
        channel: "tcp:127.0.0.1:35000?mode=normal".into(),
        image: "D-N5.bin".into(),
        backup: "backup.bin".into(),
    };
    assert!(s.prepare_image_write(a, "ecm", "8 gears", "holds 8th", "1234", image.clone()).is_err(), "a whole SHA-256");
    let w = s.prepare_image_write(a, "ecm", "8 gears", "holds 8th", &sha, image.clone()).unwrap();
    let shown = ShownWrite::of(&s.state().writes[&w]);
    assert_eq!(shown.content_hash, sha);
    for tamper in [
        ImageWrite { controller: "other".into(), ..image.clone() },
        ImageWrite { method: "other".into(), ..image.clone() },
        ImageWrite { channel: "slcan:COM5?mode=normal".into(), ..image.clone() },
        ImageWrite { image: "other.bin".into(), ..image.clone() },
        ImageWrite { backup: "elsewhere.bin".into(), ..image.clone() },
    ] {
        let err = s.check_write(w, &ShownWrite { image: Some(tamper), ..shown.clone() }).unwrap_err();
        assert!(err.to_string().contains("does not match"), "{err}");
    }
    let err = s.check_write(w, &ShownWrite { image: None, ..shown.clone() }).unwrap_err();
    assert!(err.to_string().contains("writes an image"), "{err}");
    // The draft is not what it writes: editing it leaves the plan prepared.
    s.edit(h, Edit::new("spark", Cells::cell(0, 0), Op::Add { delta: 0.5 })).unwrap();
    assert_eq!(s.state().writes[&w].status, WriteStatus::Prepared);
    s.execute_write(w, &shown).unwrap();
    assert!(s.execute_write(w, &shown).is_err(), "a plan executes once");
    // And it replays.
    let replayed = patina_session::Session::resume(s.events().to_vec(), || 0).unwrap();
    assert_eq!(replayed.state().writes[&w].image.as_ref(), Some(&image));
}
