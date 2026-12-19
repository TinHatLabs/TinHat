//! 12.3.1: the sound that goes with a screen share (shared rule with Tin Hat Web, testvectors/share-sound).
//!
//! Sound picked in the share picker while a screen share starts or is live is OWNED by that screen share: whatever
//! ends the screen share (the call bar's stop, the picker's stop, the keyboard toggle, the shared window closing, the
//! system's own stop, a restart that cannot bring the share back, a failed start, the call ending) ends that sound
//! too. Sound started any other way (the call bar's speaker button, the gear menu, Settings, a music link, the picker
//! with no screen share live) is the person's own: it survives a screen share's stop, and the app says so in words.
//! The owner is a flag on the live sound publish (call.rs `AuxAudioHandle::owned_by_screen`), not tied to the video
//! track's id, so a quality change or a republish of the video keeps it. The owned sound starts only once the video
//! is published, in the same step with the call locked, so a share that fails to start sends no sound.
//!
//! Pure: no call, no device. call.rs and the app's call controller ask these functions what to do.

/// Who a live sound share belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Started from the share picker together with (or into) a screen share: ends with it.
    Screen,
    /// Started on its own: the person's, survives a screen share's stop.
    Own,
}

/// What a screen share's start does with the sound picked in its picker (after its video is published).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnStart {
    /// No sound picked, or the very sound already going out: leave the sound as it is (and its owner).
    Leave,
    /// Start the picked sound (replacing any other) as owned by the screen share.
    StartOwned,
}

/// `live` = the sound going out now (source, owner); `pick` = the picker's sound ("" = "No audio").
pub fn on_share_start(live: Option<(&str, Owner)>, pick: &str) -> OnStart {
    if pick.is_empty() {
        return OnStart::Leave;
    }
    match live {
        Some((src, _)) if src == pick => OnStart::Leave,
        _ => OnStart::StartOwned,
    }
}

/// The owner of a sound picked in the share picker: the screen share's while one is live, else the person's own.
pub fn owner_for_pick(screen_live: bool) -> Owner {
    if screen_live {
        Owner::Screen
    } else {
        Owner::Own
    }
}

/// 12.3.1 (release review i): the owner a pick's start takes when it runs (with the call locked), or None = nothing
/// starts: no screen share is live and a screen share ended since the click (the share it was picked for is over; its
/// sound must not start as the person's own after the person stopped sharing).
pub fn pick_starts(screen_live: bool, screen_stopped_since_click: bool) -> Option<Owner> {
    if !screen_live && screen_stopped_since_click {
        None
    } else {
        Some(owner_for_pick(screen_live))
    }
}

/// 12.3.1 (release review #6a): what a pick in the share popover does. The popover only records the choice; the
/// controller decides from the REAL state at the click, never from the UI's copy of it (that copy follows on the next
/// UI tick: a sound that went live a moment ago is still going out, and "No audio" must stop it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnPick {
    /// A share start of this call is on its way: the pick replaces its pending pick ("No audio" = none; it also stops a
    /// sound starting or going out).
    Pending,
    /// The screen share's own sound is still starting: that start is void, and the pick (if any) starts in its place.
    ReplaceStart,
    /// "No audio" while a sound is starting or going out: it stops.
    Stop,
    /// Another sound while a sound is starting or going out: it replaces that sound. Its owner is decided with the call
    /// locked ([`owner_for_pick`]: the screen share's while one is live, else the person's).
    Replace,
    /// Nothing is starting or going out: the pick is a choice only (the next Start or "Share audio" uses it).
    ChoiceOnly,
}

/// `pending_here` = a share start of THIS call is on its way; `owned_starting` = the screen share's own sound is still
/// starting; `going_out` = any sound is starting or going out (the marks read before the live slot).
pub fn on_pick(pending_here: bool, owned_starting: bool, going_out: bool, pick: &str) -> OnPick {
    if pending_here {
        OnPick::Pending
    } else if owned_starting {
        OnPick::ReplaceStart
    } else if !going_out {
        OnPick::ChoiceOnly
    } else if pick.is_empty() {
        OnPick::Stop
    } else {
        OnPick::Replace
    }
}

/// What the end of a screen share (any path) does with the sound going out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnEnd {
    /// No sound going out.
    Nothing,
    /// The screen share's own sound: it ends now, before the video is taken down.
    Stop,
    /// The person's own sound: it keeps going, and the app says so in words at that moment.
    KeepAndSay,
}

pub fn on_screen_end(live: Option<Owner>) -> OnEnd {
    match live {
        None => OnEnd::Nothing,
        Some(Owner::Screen) => OnEnd::Stop,
        Some(Owner::Own) => OnEnd::KeepAndSay,
    }
}

/// Is sound being shared, as the UI shows it: a sound publish is live, or a start (also a replace, whose old handle is
/// already gone while the new one publishes) is still running. Queried from the real state on every UI tick, in both
/// directions, so no late "unpublished" of an old publish can leave the UI saying "no audio" while a new one goes out.
pub fn sound_shown(live: bool, starting: bool) -> bool {
    live || starting
}

/// The call bar's labelled pill ("Sharing sound: …" + Stop): whenever sound goes out without a screen share.
pub fn pill_shown(sound_live: bool, screen_live: bool) -> bool {
    sound_live && !screen_live
}

/// The screen button's tip says the sound keeps going: a screen share is live with the person's own sound.
pub fn screen_tip_says_sound_keeps_going(screen_live: bool, live: Option<Owner>) -> bool {
    screen_live && live == Some(Owner::Own)
}

/// 12.3.1: a screen share belongs to the call Share was pressed in (`pressed` = that call's capture session). When the
/// picker answers, it starts only if that very call is still the one here (`call_now` = the call object's session,
/// `session_now` = the capture leases' session): after a Leave, or a Leave and a join of another call, nothing starts.
pub fn share_still_bound(pressed: Option<u64>, call_now: Option<u64>, session_now: Option<u64>) -> bool {
    pressed.is_some() && call_now == pressed && session_now == pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn vectors() -> Value {
        serde_json::from_str(include_str!("../../../testvectors/share-sound/vectors.json")).expect("vectors.json")
    }

    /// The model the vectors describe, driven by the rule functions above (the app's and call.rs's code paths call
    /// the same functions; the source checks in call.rs / call_ctl.rs tie every end path to them).
    #[derive(Default)]
    struct Model {
        screen: bool,
        sound: Option<(String, Owner)>,
        notice: Option<&'static str>,
        /// a share pressed whose video is not out yet: the sound it will start
        pending: Option<String>,
        /// every sound start that went out, in order (a vector's "published")
        published: Vec<String>,
        /// the UI's copy of (screen live, sound going out), refreshed only by a "tick" step (release review #6a)
        copy: (bool, bool),
        /// a share pressed in a call left since, its picker still open (release review 6b)
        stale: Option<String>,
        /// a pick whose start has not run yet, and the screen stops counted at its click (release review i)
        late: Option<(String, u32)>,
        /// screen shares ended so far (any path)
        screen_stops: u32,
        /// a pick clicked whose handler has not run yet, and the screen stops at the click (review E4)
        clicked: Option<(String, u32)>,
    }

    /// One rule set: the fixed one (the functions above) or 12.3.0's (for the planted control).
    trait Rules {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool);
        fn end(&self, m: &mut Model);
        fn popover_stop(&self, m: &mut Model);
        fn pick_while_live(&self, m: &mut Model, pick: &str);
        /// a pick while a pressed share's video is not out yet
        fn pick_while_starting(&self, m: &mut Model, pick: &str) {
            m.pending = Some(pick.to_string()); // the fixed rule: the share takes the last pick
        }
        /// a pick in the popover, whatever the state (release review #6a): decided from the real state
        fn pick(&self, m: &mut Model, pick: &str) {
            match on_pick(m.pending.is_some(), false, m.sound.is_some(), pick) {
                OnPick::Pending => self.pick_while_starting(m, pick),
                OnPick::Stop => m.sound = None,
                OnPick::Replace => {
                    m.sound = Some((pick.to_string(), owner_for_pick(m.screen)));
                    m.published.push(pick.to_string());
                }
                OnPick::ReplaceStart | OnPick::ChoiceOnly => {}
            }
        }
        /// the picker of a call left since answers with a failure: the fixed rule ends nothing here (its own call and
        /// attempt only)
        fn stale_fails(&self, m: &mut Model) {
            m.stale = None;
        }
        /// review D1: the screen stops a pick's start is measured against: the ones read at the click
        fn snapshot(&self, at_click: u32, _at_handler: u32) -> u32 {
            at_click
        }
        /// (planted controls only) a replace that leaves the old sound going
        fn keeps_old_sound(&self) -> bool {
            false
        }
        /// release review i: a pick's start runs (the call locked): the owner from the share live now, nothing if the
        /// share it was picked for ended since the click
        fn start_runs(&self, m: &mut Model) {
            if let Some((pick, stops)) = m.late.take() {
                if let Some(owner) = pick_starts(m.screen, m.screen_stops != stops) {
                    m.sound = Some((pick.clone(), owner));
                    m.published.push(pick);
                }
            }
        }
    }

    struct Fixed;
    impl Rules for Fixed {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) {
            if m.screen {
                return; // a second start while sharing is refused (the controller returns at once)
            }
            if !video_ok {
                // the start-failure branch: no owned sound may outlive a failed start
                if let OnEnd::Stop = on_screen_end(m.sound.as_ref().map(|s| s.1)) {
                    m.sound = None;
                }
                return;
            }
            m.screen = true;
            if on_share_start(m.sound.as_ref().map(|(s, o)| (s.as_str(), *o)), pick) == OnStart::StartOwned {
                m.sound = Some((pick.to_string(), Owner::Screen));
                m.published.push(pick.to_string());
            }
        }
        fn end(&self, m: &mut Model) {
            if !m.screen {
                return;
            }
            match on_screen_end(m.sound.as_ref().map(|s| s.1)) {
                OnEnd::Stop => m.sound = None,
                OnEnd::KeepAndSay => m.notice = Some("stillShared"),
                OnEnd::Nothing => {}
            }
            m.screen = false;
        }
        fn popover_stop(&self, m: &mut Model) {
            if m.screen {
                self.end(m)
            } else {
                m.sound = None
            }
        }
        fn pick_while_live(&self, m: &mut Model, pick: &str) {
            m.sound = if pick.is_empty() { None } else { Some((pick.to_string(), owner_for_pick(m.screen))) };
        }
    }

    /// 12.3.0: the picker started the sound in parallel with the video (live even when the share failed), nothing
    /// ended it with the screen share, and the picker's own stop threw before it reached the sound.
    struct Old1230;
    impl Rules for Old1230 {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) {
            if m.screen {
                return;
            }
            if !pick.is_empty() && m.sound.as_ref().map(|s| s.0.as_str()) != Some(pick) {
                m.sound = Some((pick.to_string(), Owner::Own));
            }
            m.screen = video_ok;
        }
        fn end(&self, m: &mut Model) {
            m.screen = false;
        }
        fn popover_stop(&self, m: &mut Model) {
            m.screen = false; // stopScreen ran; the handler threw before stopMusic
        }
        fn pick_while_live(&self, m: &mut Model, pick: &str) {
            m.sound = if pick.is_empty() { None } else { Some((pick.to_string(), Owner::Own)) };
        }
        fn pick_while_starting(&self, m: &mut Model, pick: &str) {
            // 12.3.0: the sound already went out at the press; the pick changed it at once
            m.sound = if pick.is_empty() { None } else { Some((pick.to_string(), Owner::Own)) };
            m.pending = Some(String::new());
        }
    }

    /// The first 12.3.1 cut (bc1e94f43): a pick while the share started did nothing (the popover only reacted to a
    /// playing sound, and none plays before the video): the pressed sound went out although deselected.
    struct FirstCut;
    impl Rules for FirstCut {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn pick_while_starting(&self, _m: &mut Model, _pick: &str) {}
    }

    /// A planted cut for the publish count: the pressed sound goes out with the video and the pick replaces it after
    /// (the right final state, but the deselected sound was sent first).
    struct SendThenReplace;
    impl Rules for SendThenReplace {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn pick_while_starting(&self, m: &mut Model, pick: &str) {
            let pressed = m.pending.take().unwrap_or_default();
            Fixed.start(m, &pressed, true);
            m.screen = false; // (the video goes out at videoOut)
            m.pending = Some(pick.to_string());
            if pick.is_empty() { m.sound = None; }
        }
    }

    /// The head before release review #6a (88a539227): the popover decided a pick from the UI's copy of the state; a sound
    /// that went live since the last UI tick was not seen ("No audio" skipped, another sound only a choice), and a pick
    /// with the copy saying "no screen share" started the sound as the person's own (it survived the share's stop).
    struct MirrorCut;
    impl Rules for MirrorCut {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn pick(&self, m: &mut Model, pick: &str) {
            if m.pending.is_some() {
                return self.pick_while_starting(m, pick);
            }
            let (screen, sound) = m.copy;
            if !sound {
                return; // the copy says nothing is going out: a choice only
            }
            if pick.is_empty() {
                m.sound = None;
            } else {
                m.sound = Some((pick.to_string(), owner_for_pick(screen)));
                m.published.push(pick.to_string());
            }
        }
    }

    /// 6a before release review i: the pick's start took the owner from the share live when it ran, whatever ended
    /// since the click: a sound picked for a share stopped meanwhile started as the person's own, after the stop.
    struct LateOwnerCut;
    impl Rules for LateOwnerCut {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn start_runs(&self, m: &mut Model) {
            if let Some((pick, _)) = m.late.take() {
                m.sound = Some((pick.clone(), owner_for_pick(m.screen)));
                m.published.push(pick);
            }
        }
    }

    /// Before review D1: the snapshot was taken in the handler, after the decision: a share that ended by itself between
    /// the click and the handler was not seen, and the sound started as the person's own.
    struct LateSnapshotCut;
    impl Rules for LateSnapshotCut {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn snapshot(&self, _at_click: u32, at_handler: u32) -> u32 { at_handler }
    }
    /// A pick that does not take the sound going out down (it stays on air when the pick's start then starts nothing).
    struct NoTeardownCut;
    impl Rules for NoTeardownCut {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn keeps_old_sound(&self) -> bool { true }
    }

    /// Before release review 6b: the pending pick was not bound to its call (a pick in the next call went into a press
    /// whose picker stayed open in the last one) …
    struct SessionlessCut;
    impl Rules for SessionlessCut {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn pick(&self, m: &mut Model, pick: &str) {
            if m.stale.is_some() && m.pending.is_none() {
                m.stale = Some(pick.to_string()); // swallowed
                return;
            }
            Fixed.pick(m, pick)
        }
    }
    /// … and its failure clean-up ended "an owned sound" in whatever call was there, counting as a stop for that call's
    /// press: the press's sound was void.
    struct UnscopedCut;
    impl Rules for UnscopedCut {
        fn start(&self, m: &mut Model, pick: &str, video_ok: bool) { Fixed.start(m, pick, video_ok) }
        fn end(&self, m: &mut Model) { Fixed.end(m) }
        fn popover_stop(&self, m: &mut Model) { Fixed.popover_stop(m) }
        fn pick_while_live(&self, m: &mut Model, pick: &str) { Fixed.pick_while_live(m, pick) }
        fn stale_fails(&self, m: &mut Model) {
            m.stale = None;
            if m.pending.is_some() {
                m.pending = Some(String::new()); // its start is void: no sound
            }
            if !m.screen && m.sound.as_ref().is_some_and(|s| s.1 == Owner::Screen) {
                m.sound = None;
            }
        }
    }

    fn run(rules: &dyn Rules, steps: &[Value]) -> Model {
        let mut m = Model::default();
        for s in steps {
            let s = s.as_str().expect("step");
            let (op, arg) = s.split_once(':').unwrap_or((s, ""));
            m.notice = None; // the notice belongs to the step that showed it
            match op {
                "shareWithSound" => rules.start(&mut m, arg, true),
                // a share pressed, its video still preparing (the portal / the publish); then its video goes out
                "sharePress" => m.pending = Some(arg.to_string()),
                "pickWhileStarting" => {
                    assert!(m.pending.is_some(), "pickWhileStarting needs a pressed share");
                    rules.pick_while_starting(&mut m, arg)
                }
                "videoOut" => {
                    // (no share on its way any more, e.g. left meanwhile: nothing starts)
                    if let Some(pick) = m.pending.take() {
                        rules.start(&mut m, &pick, true)
                    }
                }
                "videoFails" => {
                    let pick = m.pending.take().expect("videoFails needs a pressed share");
                    rules.start(&mut m, &pick, false)
                }
                "shareFails" | "portalCancel" => rules.start(&mut m, arg, false),
                "soundAlone" => m.sound = Some((arg.to_string(), Owner::Own)),
                "pickWhileLive" => {
                    assert!(m.screen, "pickWhileLive needs a live screen share");
                    rules.pick_while_live(&mut m, arg)
                }
                "speakerStop" => m.sound = None,
                // release review #6a: a pick in the popover in any state, and the UI tick that refreshes the UI's copy
                "pick" => rules.pick(&mut m, arg),
                "tick" => m.copy = (m.screen, m.sound.is_some()),
                // release review i: a pick decided at the click whose start runs at "startRuns" (the worker waits for the
                // call): a replace voids every older start and ends the sound going out (first thing in its worker)
                "pickLate" => match on_pick(m.pending.is_some(), false, m.sound.is_some(), arg) {
                    OnPick::Pending => rules.pick_while_starting(&mut m, arg),
                    OnPick::Stop => m.sound = None,
                    OnPick::Replace => {
                        m.sound = None;
                        m.late = Some((arg.to_string(), m.screen_stops));
                    }
                    OnPick::ReplaceStart | OnPick::ChoiceOnly => {}
                },
                "startRuns" => rules.start_runs(&mut m),
                // review E4: the click (its stops read) and its handler (the decision, the stop, the late start) apart, so
                // a share can end by itself in between
                "pickClick" => m.clicked = Some((arg.to_string(), m.screen_stops)),
                "pickHandler" => {
                    let (pick, at) = m.clicked.take().expect("pickHandler needs a pickClick");
                    match on_pick(m.pending.is_some(), false, m.sound.is_some(), &pick) {
                        OnPick::Pending => rules.pick_while_starting(&mut m, &pick),
                        OnPick::Stop => m.sound = None,
                        OnPick::Replace => {
                            if !rules.keeps_old_sound() {
                                m.sound = None;
                            }
                            let stops = rules.snapshot(at, m.screen_stops);
                            m.late = Some((pick, stops));
                        }
                        OnPick::ReplaceStart | OnPick::ChoiceOnly => {}
                    }
                }
                // release review 6b: Leave with a share's picker still open (the press stays, bound to the call left),
                // then that picker answers in the next call: with a failure, or with a source (bound check: nothing)
                "leavePickerOpen" => {
                    m.screen = false;
                    m.sound = None;
                    m.stale = m.pending.take();
                }
                "staleFails" => rules.stale_fails(&mut m),
                "staleVideoOut" => m.stale = None,
                "callBarStop" | "commandToggle" | "captureDied" | "systemStop" | "windowClosed" | "resizeGiveUp"
                | "restartStaysStopped" | "restartFails" => {
                    m.screen_stops += m.screen as u32;
                    rules.end(&mut m)
                }
                "popoverStop" => {
                    m.screen_stops += m.screen as u32;
                    rules.popover_stop(&mut m)
                }
                "qualityChange" | "restartOk" | "sourceSwitch" => {} // the video is republished; the sound and its owner stay
                "leave" => {
                    m.screen = false;
                    m.sound = None; // the call's close drains every sound publish
                    m.pending = None; // a share on its way is bound to the call it was pressed in
                    m.late = None; // a pick's start finds no call: nothing starts
                }
                "rejoin" => {} // nothing comes back: the share carry brings back the video of an automatic rejoin only
                other => panic!("unknown step {other}"),
            }
        }
        m
    }

    fn sound_name(m: &Model) -> &'static str {
        match m.sound.as_ref().map(|s| s.1) {
            None => "off",
            Some(Owner::Screen) => "owned",
            Some(Owner::Own) => "own",
        }
    }

    fn check(rules: &dyn Rules, case: &Value) -> Result<(), String> {
        let name = case["name"].as_str().unwrap();
        let m = run(rules, case["steps"].as_array().unwrap());
        let e = &case["expect"];
        let mut bad = Vec::new();
        if e["screen"].as_bool().unwrap() != m.screen {
            bad.push(format!("screen {}", m.screen));
        }
        if e["sound"].as_str().unwrap() != sound_name(&m) {
            bad.push(format!("sound {}", sound_name(&m)));
        }
        if let Some(want) = e["published"].as_array() {
            let want: Vec<&str> = want.iter().map(|x| x.as_str().unwrap()).collect();
            if m.published != want {
                bad.push(format!("published {:?}", m.published));
            }
        }
        if let Some(want) = e["soundName"].as_str() {
            if m.sound.as_ref().map(|s| s.0.as_str()) != Some(want) {
                bad.push(format!("sound name {:?}", m.sound.as_ref().map(|s| s.0.clone())));
            }
        }
        let notice = e["notice"].as_str();
        if notice != m.notice {
            bad.push(format!("notice {:?}", m.notice));
        }
        let live = m.sound.as_ref().map(|s| s.1);
        if e["pill"].as_bool().unwrap() != pill_shown(live.is_some(), m.screen) {
            bad.push("pill".into());
        }
        if e["screenTipKeepsGoing"].as_bool().unwrap() != screen_tip_says_sound_keeps_going(m.screen, live) {
            bad.push("screen tip".into());
        }
        if bad.is_empty() {
            Ok(())
        } else {
            Err(format!("{name}: {}", bad.join(", ")))
        }
    }

    #[test]
    fn every_vector_case_holds() {
        let v = vectors();
        let cases = v["cases"].as_array().unwrap();
        assert!(cases.len() >= 20, "the stop matrix");
        let fails: Vec<String> = cases.iter().filter_map(|c| check(&Fixed, c).err()).collect();
        assert!(fails.is_empty(), "{fails:#?}");
    }

    /// The planted control: 12.3.0's behaviour fails the call-bar stop, the failed start and the picker's stop, and
    /// passes the cases it got right (leave, the person's own sound surviving).
    #[test]
    fn the_12_3_0_rules_fail_the_stop_cases() {
        let v = vectors();
        let cases = v["cases"].as_array().unwrap();
        let by = |n: &str| cases.iter().find(|c| c["name"] == n).unwrap_or_else(|| panic!("case {n}"));
        for n in ["call-bar stop ends the share's sound", "share fails to start: no sound goes out", "popover stop ends the share's sound",
                  "shared window closed ends the share's sound", "popover stop after a failed start ends the sound"] {
            assert!(check(&Old1230, by(n)).is_err(), "12.3.0 must fail: {n}");
        }
        assert!(check(&Old1230, by("leave ends everything")).is_ok());
        let failing = cases.iter().filter(|c| check(&Old1230, c).is_err()).count();
        assert!(failing >= 10, "12.3.0 fails most of the matrix ({failing})");
    }

    /// Release review #6: the first 12.3.1 cut fails the "picked while starting" cases; the fixed rules pass them.
    #[test]
    fn a_pick_while_the_share_starts_wins() {
        let v = vectors();
        let cases: Vec<&Value> = v["cases"].as_array().unwrap().iter()
            .filter(|c| c["steps"].as_array().unwrap().iter().any(|s| s.as_str().unwrap().starts_with("pickWhileStarting"))).collect();
        assert!(cases.len() >= 3, "the cases are there");
        for c in &cases {
            assert!(check(&Fixed, c).is_ok(), "{:?}", check(&Fixed, c));
            // the deselected sound and the replaced one: the first cut sent the pressed sound
            let e = &c["expect"];
            // (a second press: the model has one pending pick, so the first cut's pressed-sound fallback can't show here;
            // the source checks in call_ctl.rs and the plants pin that one)
            let second_press = c["steps"].as_array().unwrap().iter().filter(|s| s.as_str().unwrap().starts_with("sharePress")).count() > 1;
            if !second_press && ((e["sound"] == "off" && e["screen"] == true) || e["soundName"].is_string()) {
                assert!(check(&FirstCut, c).is_err(), "the first cut must fail: {}", c["name"]);
            }
        }
        assert!(cases.iter().filter(|c| check(&FirstCut, c).is_err()).count() >= 2);
        // (astra D) the publishes are pinned too: sending the deselected sound first and replacing it fails every case
        for c in &cases {
            assert!(c["expect"]["published"].is_array(), "{}: the publishes are pinned", c["name"]);
            assert!(check(&SendThenReplace, c).is_err(), "sending the pressed sound first must fail: {}", c["name"]);
        }
    }

    /// Release review #6a: a pick decided from the UI's copy fails the "before the UI shows it" cases; the fixed rule
    /// (the real state) passes them. Each case: the source AND the owner, and the sound that goes out.
    #[test]
    fn a_pick_is_decided_from_the_real_state_not_the_uis_copy() {
        let v = vectors();
        let cases: Vec<&Value> = v["cases"].as_array().unwrap().iter()
            .filter(|c| c["steps"].as_array().unwrap().iter().any(|s| s.as_str().unwrap().starts_with("pick:"))).collect();
        assert!(cases.len() >= 4, "the cases are there");
        for c in &cases {
            assert!(check(&Fixed, c).is_ok(), "{:?}", check(&Fixed, c));
        }
        let fails: Vec<&str> = cases.iter().filter(|c| check(&MirrorCut, c).is_err()).map(|c| c["name"].as_str().unwrap()).collect();
        assert!(fails.len() >= 3, "deciding from the UI's copy must fail: {fails:?}");
        assert_eq!(on_pick(true, true, true, ""), OnPick::Pending);
        assert_eq!(on_pick(false, true, true, "a"), OnPick::ReplaceStart);
        assert_eq!(on_pick(false, false, false, "a"), OnPick::ChoiceOnly);
        assert_eq!(on_pick(false, false, false, ""), OnPick::ChoiceOnly);
        assert_eq!(on_pick(false, false, true, ""), OnPick::Stop);
        assert_eq!(on_pick(false, false, true, "b"), OnPick::Replace);
    }

    /// Release review i: a pick whose start runs after the screen share it was picked for ended starts nothing (not as
    /// the person's own); with the share still live it is the share's, with none ever live the person's.
    #[test]
    fn a_pick_whose_start_runs_after_its_share_ended_starts_nothing() {
        let v = vectors();
        let cases = v["cases"].as_array().unwrap();
        let by = |n: &str| cases.iter().find(|c| c["name"] == n).unwrap_or_else(|| panic!("case {n}"));
        let ended = by("a sound picked while the share and its sound are live, the share stopped before that sound starts: nothing starts");
        let live = by("a sound picked while the share is live starts as the share's when its start runs, and ends with the share");
        let own = by("a sound picked over the person's own sound with no share starts as the person's own when its start runs");
        // (review D1) the share ending by itself (window closed) between the click and the start: the same rule
        let itself = by("a sound picked while the share and its sound are live, the shared window closing by itself before that sound starts: nothing starts");
        assert!(check(&Fixed, itself).is_ok() && check(&LateOwnerCut, itself).is_err());
        // (review E4) the share ends by itself between the click and its handler, with the person's own sound going: the
        // old order (the snapshot in the handler) starts B as the person's own; a pick that leaves A going keeps A
        let between = by("a sound picked over the person's own sound while sharing, the shared window closing by itself between the click and its handling: the own sound ends and nothing starts");
        assert!(check(&Fixed, between).is_ok(), "{:?}", check(&Fixed, between));
        assert!(check(&LateSnapshotCut, between).is_err(), "the snapshot after the decision must fail");
        assert!(check(&NoTeardownCut, between).is_err(), "a pick that leaves the old sound going must fail");
        for c in [ended, live, own] {
            assert!(check(&Fixed, c).is_ok(), "{:?}", check(&Fixed, c));
        }
        assert!(check(&LateOwnerCut, ended).is_err(), "the owner taken when the start runs, whatever ended since the click, must fail");
        assert!(check(&LateOwnerCut, live).is_ok() && check(&LateOwnerCut, own).is_ok());
        assert_eq!(pick_starts(false, true), None);
        assert_eq!(pick_starts(true, true), Some(Owner::Screen));
        assert_eq!(pick_starts(true, false), Some(Owner::Screen));
        assert_eq!(pick_starts(false, false), Some(Owner::Own));
    }

    /// Release review 6b: a press whose picker stayed open across a Leave neither swallows a pick of the next call nor
    /// voids the next call's sound by failing. Source AND owner, and the sound that goes out.
    #[test]
    fn a_share_press_belongs_to_its_call_also_for_picks_and_failures() {
        let v = vectors();
        let cases = v["cases"].as_array().unwrap();
        let by = |n: &str| cases.iter().find(|c| c["name"] == n).unwrap_or_else(|| panic!("case {n}"));
        let swallow = by("a sound picked in the next call is not swallowed by a share picker left open in the last call");
        let voids = by("an old share picker that fails after the next call's Share press does not void that press's sound");
        assert!(check(&Fixed, swallow).is_ok() && check(&Fixed, voids).is_ok());
        assert!(check(&SessionlessCut, swallow).is_err(), "a pick swallowed by the old call's press must fail");
        assert!(check(&UnscopedCut, voids).is_err(), "the old picker's failure voiding the new press must fail");
    }

    /// The share pressed in one call and confirmed in the picker later: the sequences (press, leave, join another, answer).
    #[test]
    fn a_share_starts_only_in_the_call_it_was_pressed_in() {
        let a = Some(7);
        assert!(share_still_bound(a, a, a), "the same call: it starts");
        assert!(!share_still_bound(a, None, None), "left, no call now: nothing starts");
        assert!(!share_still_bound(a, Some(8), Some(8)), "left and joined another call (another room or the same room again): nothing starts");
        assert!(!share_still_bound(a, a, None), "the Leave already ended the call's leases, the teardown still runs: nothing starts");
        assert!(!share_still_bound(a, Some(8), a) && !share_still_bound(a, a, Some(8)), "any mismatch: nothing starts");
        assert!(!share_still_bound(None, None, None) && !share_still_bound(None, a, a), "pressed with no call: nothing starts");
    }

    #[test]
    fn the_words_are_there_and_plain() {
        let v = vectors();
        let w = &v["words"];
        for k in ["pill", "pillStop", "pillStopName", "stillShared", "stillSharedAction", "screenTipKeepsGoing", "notConfirmed", "shareCallChanged"] {
            let s = w[k].as_str().unwrap_or_else(|| panic!("word {k}"));
            assert!(!s.trim().is_empty() && !s.contains('<'), "{k}");
        }
        for k in ["pill", "pillStopName", "stillShared"] {
            assert_eq!(w[k].as_str().unwrap().matches("%1").count(), 1, "{k} names the sound once");
        }
    }

    /// 12.3.0's mirror only ever CLEARED the flag when the slot was empty; a replace (old handle removed, new publish
    /// awaited) emptied it for a moment, the flag went false and stayed false while the new sound went out (measured:
    /// "no audio" + a "Share audio" button that offered to start, with tones at the receiver for minutes).
    #[test]
    fn the_shown_state_follows_the_real_state_through_a_replace() {
        // (slot live, starts in flight) at each UI tick of: old live → replace begins → old retired, new publishing →
        // new stored → start done
        let ticks = [(true, false), (true, true), (false, true), (true, true), (true, false)];
        let fixed: Vec<bool> = ticks.iter().map(|&(l, s)| sound_shown(l, s)).collect();
        assert_eq!(fixed, [true; 5], "never 'no audio' while sound goes out");
        // the old mirror: clear-only on an empty slot
        let mut flag = true;
        let old: Vec<bool> = ticks.iter().map(|&(l, _)| { if flag && !l { flag = false } flag }).collect();
        assert_eq!(old.last(), Some(&false), "12.3.0 ends with the flag off while the new publish is live");
        // and the late unpublished of the OLD publish, after the new one is stored, changes nothing: the state is read
        assert!(sound_shown(true, false));
        // a stop: nothing live, nothing starting → off at once
        assert!(!sound_shown(false, false));
    }

    #[test]
    fn rule_functions_one_by_one() {
        assert_eq!(on_share_start(None, ""), OnStart::Leave);
        assert_eq!(on_share_start(None, "a"), OnStart::StartOwned);
        assert_eq!(on_share_start(Some(("a", Owner::Own)), "a"), OnStart::Leave);
        assert_eq!(on_share_start(Some(("a", Owner::Own)), "b"), OnStart::StartOwned);
        assert_eq!(on_share_start(Some(("a", Owner::Own)), ""), OnStart::Leave);
        assert_eq!(on_screen_end(None), OnEnd::Nothing);
        assert_eq!(on_screen_end(Some(Owner::Screen)), OnEnd::Stop);
        assert_eq!(on_screen_end(Some(Owner::Own)), OnEnd::KeepAndSay);
        assert_eq!(owner_for_pick(true), Owner::Screen);
        assert_eq!(owner_for_pick(false), Owner::Own);
        assert!(pill_shown(true, false) && !pill_shown(true, true) && !pill_shown(false, false));
        assert!(screen_tip_says_sound_keeps_going(true, Some(Owner::Own)));
        assert!(!screen_tip_says_sound_keeps_going(true, Some(Owner::Screen)) && !screen_tip_says_sound_keeps_going(false, Some(Owner::Own)));
    }
}
