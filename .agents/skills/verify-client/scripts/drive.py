#!/usr/bin/env python3
"""Run the client suite, or stream one ad-hoc query on a launched client-* run."""
import argparse
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import select
import socket
import subprocess
import sys
import threading
import time

sys.dont_write_bytecode = True

ROOT = Path(__file__).resolve().parents[4]
SKILL = Path(__file__).resolve().parents[1]
HARNESS = ROOT / '.agents/skills/verify/scripts/verify.py'
SPEC = importlib.util.spec_from_file_location('verify_harness', HARNESS)
V = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(V)
BINARY = ROOT / '.local/living/verify/target-client/debug/verify-client-probe'
BASE_QUERIES = [
    'SELECT * FROM world',
    'SELECT * FROM terrain_chunk',
    'SELECT * FROM character',
    'SELECT * FROM body',
    'SELECT * FROM vitals',
    'SELECT * FROM activity',
    'SELECT * FROM inventory',
    'SELECT * FROM resource_node',
    'SELECT * FROM structure',
    'SELECT * FROM brain',
    'SELECT * FROM mind_state',
    'SELECT * FROM persona',
    'SELECT * FROM relation',
    'SELECT * FROM belief',
    'SELECT * FROM judgment',
    'SELECT * FROM place',
    'SELECT * FROM thought',
    'SELECT * FROM chronicle',
    'SELECT * FROM stats',
    'SELECT * FROM bond_offer',
    'SELECT * FROM expecting',
    'SELECT * FROM mind_cursor',
    'SELECT * FROM know_how',
    'SELECT * FROM artifact',
    'SELECT * FROM trade_offer',
    'SELECT * FROM background',
    'SELECT * FROM gate',
]
# Private in every build: the authority's bookkeeping and developer audit truth
# (docs/PERCEPTION.md). The observer and the mind service read them as the database owner.
PRIVATE = ['attention', 'copy_state', 'lines_state', 'applied_gaze', 'cover_ground', 'fast_ask', 'far_handle', 'slumber', 'land_plan', 'clock', 'tick_mark', 'census', 'steer', 'walk_route', 'rot', 'wake', 'familiar', 'last_look', 'deliberation', 'rearing',
           'known_ground', 'remembered', 'ground_edit', 'seen_structures',
           'act_queue', 'pasture', 'tick_timer', 'slow_timer', 'infant_cry',
           'combat_seen', 'fight_seen', 'missile', 'skill_use', 'readiness', 'skill_code',
           'routine', 'routine_stat', 'background', 'brain', 'mind_state', 'mind_cursor',
           'persona', 'relation', 'belief', 'judgment', 'thought', 'chronicle', 'stats',
           'bond_offer', 'community', 'membership', 'join_request', 'trade_offer',
           'expecting', 'genome', 'practice', 'activity', 'artifact', 'perceived',
           'projected', 'reveal', 'acquaintance', 'connection', 'presence',
           'guest', 'judged', 'rhythm',
           # Attention cues a mind wrote (docs/ATTENTION.md): read only by reducers and the owner.
           'cue',
           # Whom a character said it fights (relation-fight): the authority's and the owner's.
           'relation_fight',
           # The world's law revision (docs/LAW_OVERRIDE.md): the authority's cache key; `law_override` is public.
           'law_revision',
           # Handles for figures too far away to make out (far-handle, docs/STRANGERS.md §1): the authority's only.
           'far_handle',
           # A sleeper's waiting reasons (fix-sleep-thinking): the authority's only.
           'slumber',
           # Lines a sleeper heard and did not wake for, told once it wakes (fix-sleep-talk): the authority's only.
           'heard_asleep',
           # Records the world's rules keep (docs/WORLD_RULES.md); a player reads its own via my_records.
           'record', 'record_party', 'record_clock',
           # A world's own law values (its seed's `rules`; docs/WORLD_RULES.md, since laws-2).
           'world_law',
           # A floor module's staged genesis (floor.rs), private since floors were added.
           'floor_seed', 'genesis_timer',
           # Cover geometry derived after creation (geometry.rs, cover-genesis).
           'cover_derivation', 'cover_timer', 'cover_source',
           # Frames: what each player was last shown of others (docs/PERCEPTION.md, "Frames").
           'motion_seen', 'fighter_seen', 'doing_seen', 'line_seen',
           # Which character each person plays (perception.rs `current`); a player reads it through my_characters.
           'player',
           # Heard, not seen (fov-1): who each player hears, its secret salt, and every change of a
           # world law on a running world (`set_world_law`).
           'heard', 'hear_salt', 'law_change',
           # When what each character can make of others last changed (cullet-sweep,
           # docs/PERCEPTION.md "Module memory and rollback"): the perception sweep's only.
           'knowledge_epoch',
           # A mind's own heed policy and its last refusal (docs/ATTENTION_BUDGET.md "Built"): mind_heed's.
           'heed_policy',
           # A player's pins and focus (heed for players, `human_heed`): the authority's only.
           'heed_choice',
           # The learned-body pilot (docs/NEURAL_BODY.md "Built (pilot plumbing)"): a mind's brief, the
           # delegated leaf and body sessions; the mind service reads them as the owner, a body
           # controller perceives through the player views.
           'body_brief', 'body_slot', 'body_session',
           # Who heard each line (docs/COMMUNICATION.md §6); a speaker's person reads its own through my_heard.
           'line_heard',
           # What each player's character senses (the `senses` law), read through my_senses.
           'character_senses',
           # Whom each player's line said now would reach, per way (earshot); read through my_earshot.
           'character_earshot',
           # How each player's acts and death came out, in codes; read through my_act_outcomes.
           'act_outcome',
           # What each character has seen of resources, and where a mind's character stands when
           # its talk turn asks (talk-places): the mind service's only.
           'seen_stock', 'standing',
           # What each character saw inside stores (perception parity, `perceived_holds_on`):
           # a player reads its own through my_seen_stores.
           'seen_store',
           # A person's look and the world's look lines (docs/LOOK.md): a client gets only the
           # `lk_` key on its seen_characters rows.
           'look', 'look_line',
           # Each person's body sex (sex-1, docs/LIVING_CORE.md "Body sex"): private in every build;
           # a player reads its own through my_sex and perceives others' only as drawn. What each mind
           # remembers of others' bodies (`sex_seen`): the mind service reads it as the owner.
           'sex', 'sex_seen',
           # The near tier's copies (frame-views): a player reads them through seen_*_near.
           'motion_near', 'fighter_near', 'doing_near',
           # Each finished skill use for exporters (an event table), and the dead whose uses go
           # after the grace (skill-use-drain, docs/COMBAT.md "Skill uses"): the owner's only.
           'skill_use_event', 'dead_skill_use_due']
# Private in the default `scoped` build; public only in a LIVING_PERCEPTION=open build (diagnostics).
SCOPED = ['body', 'character', 'fighter', 'doing', 'vitals', 'experience', 'place', 'audience',
          'inventory', 'know_how']
# The per-sender views: what a player perceives and its own state.
# The tables filtered per client by row-level security (`viewer = :sender`): the cue event tables
# (frame-views), the public motion copies and the mirror of a player's projections (battle-views).
# Each has its isolation case (`cues.py`, `motion_tables.py`, the copy tables, `combat_feed.py`, `lines_table.py`, `heed_rows.py`) and is named in docs/TICK_RATE.md's pin list.
RLS_TABLES = ['seen_body_cue', 'seen_fighter_cue', 'seen_doing_cue', 'seen_body_copy', 'seen_character_copy', 'seen_fighter_copy', 'combat_feed', 'experience_copy', 'seen_throng']
VIEWS = ['seen_bodies', 'seen_characters', 'seen_fighters', 'seen_doing', 'my_body', 'my_fighter', 'my_doing', 'my_characters',
         'my_vitals', 'my_experience', 'my_places', 'my_inventory', 'my_know_how',
         'my_deliberations', 'my_combat', 'my_readiness', 'my_skill_uses', 'my_records', 'my_offers', 'my_kin', 'my_bond_offers', 'my_community', 'heard_sounds', 'my_heard', 'my_senses', 'my_senses_v2', 'my_earshot', 'my_act_outcomes', 'my_known_names', 'my_seen_stores', 'my_sex', 'seen_pasture',
         # The near and far tiers of the three copy-backed views (frame-views; scripts/cues.py proves them).
         'seen_bodies_near', 'seen_bodies_far', 'seen_fighters_near', 'seen_fighters_far', 'seen_doing_near', 'seen_doing_far']
SEEN = ['seen_bodies', 'seen_characters', 'seen_fighters', 'seen_doing']
# The player's own living character's body, fighter and doing rows (others' come as copies in seen_*).
BODY = ['my_body', 'my_fighter', 'my_doing']
OWN = BODY + ['my_characters', 'my_vitals', 'my_experience', 'my_places', 'my_inventory', 'my_know_how', 'my_offers', 'my_kin', 'my_bond_offers', 'my_community', 'my_heard', 'my_senses', 'my_senses_v_2', 'my_earshot', 'my_act_outcomes', 'my_known_names', 'my_seen_stores', 'my_sex']
OPAQUE = {4, 7}             # rock, wall (living_rules::map::Terrain); a drop (8) and a low thing (9) are see-through
UNWALKABLE = {2, 4, 7, 8, 9}  # water, rock, wall, drop, low
# The player's combat input (docs/COMBAT.md): refusals are recorded and told through
# `my_combat`, so these calls succeed for any living character.
PLAYER = {'use_skill': ['strike', 0, 0.0, 0.0], 'release_skill': ['block'],
          # The player's look (fov-1): any living character may send it.
          'human_face': [1.0, 0.0], 'human_gaze': [1],
          # Heed for players: no pins and no focus (clears the choice), for any living character.
          'human_heed': [{'pins': [], 'focus': {'none': []}, 'pin_at': {'none': []}}]}
MIND = ['mind_routines', 'mind_install', 'mind_install_way', 'mind_say', 'mind_act', 'mind_skip',
        'mind_consolidated', 'mind_update', 'mind_judged', 'mind_where', 'mind_heed']
# Procedures (their answer goes to the caller alone), under the same controller rule: a talk turn's
# reach (reply-timing, docs/COMMUNICATION.md §21), called for the character and someone else.
# `mind_act_checked` (bystanders-2) is driven by verify-minds `act-repair` and verify-player `gaze`.
PROCEDURES = {'mind_reach': lambda actor, other: [actor, other]}
# The fast lane's answers (docs/FAST_LANE.md): for an open request only, which exists only for a
# body its mind holds, so a player is refused even on its own character.
FAST = ['mind_patch', 'mind_fast_done']
# Whom a mind's character fights (relation-fight): the controller rule as for MIND, and never for
# a character a person plays, so the player's own call is refused too ("a person plays this
# character"); an empty list writes nothing.
PLAYED_REFUSED = {'mind_fight': lambda actor: [actor, []]}
# The learned-body pilot's reducers (docs/NEURAL_BODY.md "Built (pilot plumbing)"). With its law off
# (as shipped) each is refused to everyone in the law's words; `body_close` follows the controller
# rule (another's character: "not your character"; one's own: nothing to close). With the law on,
# verify-minds `delegate-body` drives them.
BODY_LAW = 'the body_delegate_on law is off'
BODY = {'mind_body_brief': lambda actor: [actor, 0, {'some': {'goal': 'engage', 'target': 0, 'stance': 'even', 'risk': 0.5, 'style': 0.5, 'ttl_s': 10.0, 'rationale': '', 'traits': []}}],
        'body_open': lambda actor: [actor, {'__identity__': '0x' + '11' * 32}],
        'body_beat': lambda actor: [1]}
ADMIN = {
    'set_paused': [False], 'install_script': [''], 'set_profile': [False],
    'spawn_crowd': [0, False], 'grant_know_how': [0, 'gather'], 'own_habits': [],
    'grant_repertoires': [], 'purge_dead': [], 'kill': [0, 'probe'],
    'set_background': [0, '{}'], 'grant_items': [0, 'berries', 0],
    'place_structure': [0, 'shelter'], 'set_behavior': [0, '{"wait":30}'],
    # Scene setup: a resource node beside a character (2026-11-11, goods-1).
    'place_resource': [0, 'tree', 0.0, 0.0, 0.0, 0],
    'place_near': [0, 0], 'seed_communities': [], 'spawn_battle': [0], 'spawn_battle_sides': [0, 2], 'spawn_battle_sides_layout': [0, 2, 1, 0],
    'place_at': [0, 0.0, 0.0], 'spawn_skirmish': [0, 0.0], 'set_weather': [False, 0],
    'spawn_newcomer': ['probe'],
    # A floor module's runtime seed (floor.rs, admin only).
    'create_floor': ['{}'],
    # Stop a staged creation between steps, and carry it on (floor.rs, admin only).
    'stop_genesis': [], 'resume_genesis': [],
    # Change a law on a running world (fov-1, admin only).
    'set_world_law': ['fov_on', 'false'],
    # Move a live world to its seed's looks (look-1, admin only).
    'relook': ['probe'],
    # Set a living body's health (trial timelines' meeting resets, docs/COMBAT_MIND.md §5.4).
    'admin_set_vitals': [0, 100.0],
    # Give every person without one a body sex (sex-1, admin only).
    'backfill_sex': [],
}


def write(path, value):
    path.write_text(json.dumps(value, indent=2) + '\n')


def thought(reference):
    return {'kind': 'probe', 'summary': 'scripted protocol fixture',
            'detail': 'VERIFY_CLIENT_RAW_' + reference, 'latency_ms': 0, 'tokens': 0,
            'model': 'scripted-no-model-call', 'reference': reference}


def mind_args(name, actor, marker):
    t = thought(marker + '-' + name)
    return {
        'mind_routines': [actor, [{'name': 'client probe', 'graph': '{"wait":30}'}]],
        'mind_install': [actor, '{"wait":30}', marker, '', 0, 0, t],
        # A decision whose line names its way (mind-say-way); the same controller rule.
        'mind_install_way': [actor, '{"wait":30}', marker, '', 0, 'say', 0, t],
        'mind_say': [actor, '', 0, '', 0, t],
        'mind_act': [actor, ['{"do":"signal","item":"client-probe"}'], 'probe'],
        # Where the character stands, for a talk turn (talk-places): the same controller rule.
        'mind_where': [actor],
        # Whom the character keeps track of (heed): the same controller rule; a played character keeps nothing.
        'mind_heed': [actor, '{"heed": []}'],
        'mind_skip': [actor, 0, t], 'mind_consolidated': [actor, 0],
        'mind_patch': [actor, 'combat', '{"wait":30}', 1, t], 'mind_fast_done': [actor, 1, t],
        'mind_judged': [actor, [{'q': 'client probe', 'value': 0.5, 'choice': '', 'ttl_ms': 1000}]],
        'mind_update': [actor, {'persona': {'some': {'narrative': marker, 'values': [],
                         'goals': [], 'traits': '{}', 'mood': 'probe', 'pastimes': [], 'calling': ''}},
                         'relations': [], 'beliefs': {'none': []}, 'judgments': [],
                         'places': [], 'thought': {'some': t}, 'replace': False,
                         'cues': {'some': [{'for_key': 'stance:client_probe', 'why': marker, 'who_id': 0, 'who': 'wolf', 'doing': '',
                                            'phase': '', 'thing': '', 'at': '', 'within': 0.0, 'near_me': 0.0, 'source': marker}]}}],
    }[name]


class DropProxy:
    def __init__(self, drop_file):
        self.drop_file = drop_file
        self.stop = threading.Event()
        self.listener = socket.socket()
        self.listener.bind(('127.0.0.1', 0))
        self.listener.listen()
        self.listener.settimeout(.1)
        self.port = self.listener.getsockname()[1]
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.pairs = []
        self.drops = 0
        self.accepted = 0

    def __enter__(self):
        self.thread.start()
        return self

    def serve(self):
        while not self.stop.is_set():
            try:
                client, _ = self.listener.accept()
            except socket.timeout:
                continue
            except OSError:
                return
            upstream = socket.create_connection(('127.0.0.1', int(V.URL.rsplit(':', 1)[1])), timeout=5)
            self.pairs.append((client, upstream))
            self.accepted += 1
            threading.Thread(target=self.relay, args=(client, upstream), daemon=True).start()

    def relay(self, client, upstream):
        try:
            while not self.stop.is_set():
                if self.drop_file.exists() and self.drops == 0:
                    self.drops += 1
                    return
                ready, _, _ = select.select([client, upstream], [], [], .05)
                for source in ready:
                    data = source.recv(65536)
                    if not data:
                        return
                    (upstream if source is client else client).sendall(data)
        except OSError:
            pass
        finally:
            for sock in (client, upstream):
                try:
                    sock.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
                sock.close()

    def __exit__(self, *_):
        self.stop.set()
        self.listener.close()
        for pair in self.pairs:
            for sock in pair:
                try:
                    sock.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
        self.thread.join(timeout=2)


class Run:
    def __init__(self, name):
        if not re.fullmatch(r'client-[a-zA-Z0-9-]+', name):
            raise ValueError('run must be client- followed by letters, digits or hyphens')
        self.state = V.load(name)
        if self.state['db'] != 'verify-' + name or not self.state.get('published'):
            raise ValueError('launch this scratch run with verify.py first')
        if self.state.get('started_container'):
            raise ValueError('this task requires the shared container to be up before launch')
        self.directory = V.run_dir(name)
        self.mode = self.state.get('perception', 'scoped')
        self.results = []
        self.matrix = []
        self.secrets = [self.state.get(key) for key in ('token', 'token2')]

    def check(self, name, okay, evidence, detail='', known=False):
        status = ('XPASS' if okay else 'XFAIL') if known else ('PASS' if okay else 'FAIL')
        self.results.append({'check': name, 'status': status, 'evidence': evidence, 'detail': detail})
        print(f'{status} {name}: {detail}', flush=True)

    def probe(self, name, queries, token=None, seconds=0, uri=V.URL, drop_file=None,
              capture_credential=False, until_actor=None):
        request = {'uri': uri, 'db': self.state['db'], 'token': token,
                   'queries': queries, 'seconds': seconds,
                   'drop_file': str(drop_file) if drop_file else None, 'until_actor': until_actor}
        read_fd, write_fd = os.pipe() if capture_credential else (None, None)
        if write_fd is not None:
            request['credential_fd'] = write_fd
        try:
            result = subprocess.run([str(BINARY)], input=json.dumps(request), text=True,
                                    capture_output=True, timeout=65,
                                    pass_fds=(write_fd,) if write_fd is not None else ())
        finally:
            if write_fd is not None:
                os.close(write_fd)
        if read_fd is not None:
            credential = os.read(read_fd, 8192).decode()
            os.close(read_fd)
            self.secrets.append(credential)
        else:
            credential = None
        value = json.loads(V.redact(result.stdout, (*self.secrets, token)))
        value['process_exit'] = result.returncode
        value['sdk_stderr'] = V.redact(result.stderr, (*self.secrets, token))
        write(self.directory / (name + '.json'), value)
        if result.returncode:
            raise RuntimeError(f'{name} probe failed; see {name}.json')
        return (value, credential) if capture_credential else value

    def call(self, label, token, reducer, args, expected=None, expected_status=530):
        code, body = V.http(f"/v1/database/{self.state['db']}/call/{reducer}", args, token)
        okay = code == 200 if expected is None else code == expected_status and expected in body
        row = {'identity': label, 'reducer': reducer, 'args': args, 'http_status': code,
               'body': V.redact(body, (*self.secrets, token)), 'expected': expected or 'accepted', 'pass': okay}
        row = json.loads(V.redact(json.dumps(row), (*self.secrets, token)))
        self.matrix.append(row)
        write(self.directory / 'reducers.json', self.matrix)
        V.log(self.state, f"client {label} {reducer}{json.dumps(args)} -> {code} {body.strip()}", secrets=(*self.secrets, token))
        return okay

    def call_procedure(self, label, token, procedure, args, expected=None):
        """A procedure's typed `Result` is its answer: a refusal may come back as an `Err` value, so
        it passes when its words are in the body whatever the status; an accepted call is a 200
        without an error."""
        code, body = V.http(f"/v1/database/{self.state['db']}/call/{procedure}", args, token)
        okay = expected in body if expected is not None else code == 200 and not re.search(r'"(err|Err)"', body)
        row = {'identity': label, 'reducer': procedure, 'procedure': True, 'args': args, 'http_status': code,
               'body': body, 'expected': expected or 'accepted', 'pass': okay}
        self.matrix.append(row)
        write(self.directory / 'reducers.json', self.matrix)
        V.log(self.state, f"client {label} {procedure}{json.dumps(args)} -> {code} {body.strip()}")
        return okay

    def query(self, query, as_player, seconds, name, as_admin=False):
        if as_player and not self.state.get('token'):
            raise ValueError('no player yet: run verify.py player join NAME first')
        if as_admin:
            self.secrets.append(V.admin_token())
        path = self.directory / (name + '.jsonl')
        stderr_path = self.directory / (name + '-sdk.log')
        request = {'uri': V.URL, 'db': self.state['db'],
                   'token': self.secrets[-1] if as_admin else self.state.get('token') if as_player else None,
                   'queries': [query], 'seconds': seconds, 'stream': True}
        final = None
        with path.open('x') as evidence, stderr_path.open('x') as sdk_log:
            with subprocess.Popen([str(BINARY)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, text=True) as process:
                def log_stderr():
                    for line in process.stderr:
                        sdk_log.write(V.redact(line, self.secrets))

                stderr_reader = threading.Thread(target=log_stderr)
                stderr_reader.start()
                try:
                    process.stdin.write(json.dumps(request))
                    process.stdin.close()
                    for line in process.stdout:
                        line = V.redact(line, self.secrets)
                        final = json.loads(line)
                        evidence.write(line)
                        evidence.flush()
                        print(line.rstrip(), flush=True)
                    code = process.wait(timeout=5)
                finally:
                    if process.poll() is None:
                        process.terminate()
                        try:
                            process.wait(timeout=5)
                        except subprocess.TimeoutExpired:
                            process.kill()
                            process.wait()
                    stderr_reader.join()
        if code or not final or final.get('event') != 'complete':
            raise RuntimeError(f'subscription failed; see {path.name} and {stderr_path.name}')

    def ad_hoc_check(self):
        marker = 'VERIFY_CLIENT_ADHOC_SPEECH'
        path = self.directory / 'adhoc-suite.jsonl'
        with (self.directory / 'adhoc-suite.log').open('x') as output:
            with subprocess.Popen([str(SKILL / 'scripts/drive.py'), '--run', self.state['run'],
                                   '--query', "SELECT * FROM chronicle WHERE kind = 'speech'",
                                   '--seconds', '4', '--save', 'adhoc-suite', '--as-admin'],
                                  stdout=output, stderr=subprocess.STDOUT) as process:
                try:
                    deadline = time.monotonic() + 25
                    while time.monotonic() < deadline:
                        if path.exists() and '"event":"initial"' in path.read_text():
                            break
                        if process.poll() is not None:
                            raise RuntimeError('ad-hoc subscription stopped before initial rows')
                        time.sleep(.05)
                    else:
                        raise RuntimeError('ad-hoc subscription did not apply within 25 seconds')
                    called = subprocess.run([str(HARNESS), 'player', '--run', self.state['run'],
                                             'say', marker], capture_output=True, text=True, timeout=30)
                    output.write(called.stdout + called.stderr)
                    if called.returncode:
                        raise RuntimeError('harness speech failed; see adhoc-suite.log')
                    code = process.wait(timeout=30)
                finally:
                    if process.poll() is None:
                        process.terminate()
                        process.wait(timeout=10)
        events = [json.loads(line) for line in path.read_text().splitlines()]
        self.check('ad-hoc speech insert', code == 0 and events[0]['event'] == 'initial' and
                   events[-1].get('event') == 'complete' and any(
                       event.get('event') == 'insert' and event.get('table') == 'chronicle' and
                       marker in event['row']['text'] for event in events), path.name)

    def source_inventory(self):
        viewer = (ROOT / 'living/viewer/src/net.rs').read_text()
        match = re.search(r'const QUERIES:.*?= &\[(.*?)\];', viewer, re.S)
        exact = re.findall(r'"(SELECT [^"]+)"', match[1])
        if exact != BASE_QUERIES:
            raise RuntimeError('viewer query set changed; update BASE_QUERIES and the feature map')
        # Tables are declared in tables.rs and in a few modules of their own (records.rs).
        tables = '\n'.join(p.read_text() for p in sorted((ROOT / 'living/authority/src').glob('*.rs')))
        accessor = lambda d: re.search(r'accessor\s*=\s*(\w+)', d)[1]
        definitions = re.findall(r'^#\[spacetimedb::table\((.*?)\)\]', tables, re.S | re.M)
        private = [accessor(d) for d in definitions if not re.search(r'\bpublic\b', d)]
        if set(private) != set(PRIVATE):
            raise RuntimeError(f'private table inventory changed; update PRIVATE: {set(private) ^ set(PRIVATE)}')
        opened = re.findall(r'^#\[cfg_attr\(open_tables, spacetimedb::table\((.*?)\)\)\]', tables, re.S | re.M)
        closed = re.findall(r'^#\[cfg_attr\(not\(open_tables\), spacetimedb::table\((.*?)\)\)\]', tables, re.S | re.M)
        scoped = [accessor(d) for d in opened if re.search(r'\bpublic\b', d)]
        if set(scoped) != set(SCOPED) or {accessor(d) for d in closed if not re.search(r'\bpublic\b', d)} != set(SCOPED):
            raise RuntimeError('scoped table inventory changed; update SCOPED')
        views = set()
        for path in (ROOT / 'living/authority/src').glob('*.rs'):
            views |= set(re.findall(r'#\[spacetimedb::view\(accessor = (\w+), public', path.read_text()))
        if views != set(VIEWS):
            raise RuntimeError(f'view inventory changed: {views ^ set(VIEWS)}')
        reducers = {}
        for path in (ROOT / 'living/authority/src').glob('*.rs'):
            text = path.read_text()
            for match in re.finditer(r'#\[spacetimedb::reducer\]\s*pub fn (\w+)\(', text):
                reducers[match[1]] = f'{path.relative_to(ROOT)}:{text[:match.start()].count(chr(10)) + 2}'
        expected = set(ADMIN) | set(MIND) | set(FAST) | set(PLAYED_REFUSED) | set(PLAYER) | set(BODY) | {'body_close'} | {'join', 'join_as', 'human_move', 'human_act', 'human_say', 'human_speak', 'tick', 'housekeeping', 'genesis_step', 'cover_step'}
        if set(reducers) != expected:
            raise RuntimeError(f'reducer inventory changed: {set(reducers) ^ expected}')
        procedures = {m[1] for path in (ROOT / 'living/authority/src').glob('*.rs')
                      for m in re.finditer(r'#\[spacetimedb::procedure\]\s*pub fn (\w+)\(', path.read_text())}
        if procedures != set(PROCEDURES) | {'mind_act_checked'}:
            raise RuntimeError(f'procedure inventory changed: {procedures ^ (set(PROCEDURES) | {"mind_act_checked"})}')
        # The cue event tables (frame-views) and the public motion copies (`seen_body_copy`,
        # battle-views) are filtered per client by row-level security, which the
        # owner bypasses; the SDK's subscribe-all helper expands the generated ALL_TABLE_NAMES,
        # cue tables included. So no program here may subscribe all (but `cues.py`, which does so as a
        # player to prove it gets only its own cues), and the owner's programs (the
        # mind service, the observer) may not name a cue table (docs/TICK_RATE.md, "Row-level
        # security, the kill switch and SpacetimeDB upgrades").
        sources = [p for d in ('living', '.agents/skills') for p in (ROOT / d).rglob('*')
                   if p.suffix in ('.rs', '.py') and p.is_file() and '/target' not in str(p)
                   and 'bindings/src/generated' not in str(p) and '/.local/' not in str(p)]
        # These subscribe all as a player, on purpose, to prove it gets only its own rows: drive.py,
        # cues.py and motion_tables.py as player C; battle_viewers.py --privacy as its spectator
        # (copy-privacy), through the probe's `all_tables` request.
        on_purpose = {'.agents/skills/verify-client/scripts/drive.py', '.agents/skills/verify-client/scripts/cues.py',
                      '.agents/skills/verify-client/scripts/motion_tables.py', '.agents/skills/verify-client/scripts/probe/src/main.rs',
                      '.agents/skills/verify-client/scripts/combat_feed.py', '.agents/skills/verify-client/scripts/lines_table.py',
                      'living/tools/battle_viewers.py'}
        everything = [str(p.relative_to(ROOT)) for p in sources
                      if re.search(r'subscribe_to_all_tables\(|SELECT \* FROM \*', p.read_text(errors='replace'))
                      and str(p.relative_to(ROOT)) not in on_purpose]
        if everything:
            raise RuntimeError(f'a program subscribes every table (cue tables included, RLS bypassed for the owner): {everything}')
        # The body controller worker (docs/NEURAL_BODY.md) names them on its session connections,
        # each with a fresh identity of its own (no token), never on the owner's: exempt by path, and
        # the owner's subscription list in that file is checked to name none.
        body_worker = ROOT / 'living/mind/src/body/mod.rs'
        if body_worker.exists():
            text = body_worker.read_text()
            control = text[text.index('let control = DbConnection::builder()'):text.index('control.run_threaded()')]
            if re.search(r'seen_(body|fighter|doing)_cue|seen_body_copy|seen_character_copy|seen_fighter_copy|combat_feed|experience_copy|seen_throng', control) or 'with_token(None::<String>)' not in text:
                raise RuntimeError('the body worker names a row-level-security table on the owner connection, or its sessions use a token')
        owners = [str(p.relative_to(ROOT)) for d in ('living/mind', 'living/viewer') for p in (ROOT / d).rglob('*.rs')
                  if '/target' not in str(p) and p != body_worker and re.search(r'seen_(body|fighter|doing)_cue|seen_body_copy|seen_character_copy|seen_fighter_copy|combat_feed|experience_copy|seen_throng', p.read_text(errors='replace'))]
        if owners:
            raise RuntimeError(f'an owner program names a row-level-security table: {owners}')
        # Every row-level-security rule, by table (docs/TICK_RATE.md, "Every RLS-filtered table",
        # the version-pin list): a new one needs its isolation case and a line there.
        rls = sorted(re.findall(r'client_visibility_filter\]\s*const \w+: spacetimedb::Filter = spacetimedb::Filter::Sql\("SELECT \* FROM (\w+) WHERE viewer = :sender"\)', tables))
        if rls != sorted(RLS_TABLES) or tables.count('client_visibility_filter]') != len(RLS_TABLES):
            raise RuntimeError(f'row-level-security inventory changed; update RLS_TABLES and the pin list: {rls}')
        # The mind service connects as the world's admin, so `require_admin` cannot refuse it an
        # admin reducer by identity: the guard is that it never calls these (its sources name none).
        never_by_minds = ['admin_set_vitals', 'kill', 'relook', 'set_world_law', 'install_script', 'backfill_sex']
        called = {r for path in (ROOT / 'living/mind/src').rglob('*.rs') for r in never_by_minds
                  if re.search(rf'reducers\.{r}(_then)?\(', path.read_text())}
        if called:
            raise RuntimeError(f'the mind service calls admin reducers it must not: {sorted(called)}')
        write(self.directory / 'source-inventory.json', {'base_queries': exact, 'private': private,
              'scoped': scoped, 'views': sorted(views), 'perception': self.mode,
              'reducers': reducers, 'sdk': '2.14.1', 'server': '2.14.1'})

    def run(self):
        self.source_inventory()
        scoped = self.mode == 'scoped'
        admin_token = V.admin_token()
        self.secrets.append(admin_token)
        # The observer reads developer audit truth as the database owner.
        initial = self.probe('observer-base', BASE_QUERIES, admin_token, seconds=4)
        if initial['status'] != 'applied':
            raise RuntimeError('observer base subscription refused; see observer-base.json')
        self.check('observer base initial rows', initial['initial']['counts']['character'] > 0 and
                   initial['initial']['counts']['world'] == 1, 'observer-base.json')
        self.check('observer base live updates', initial['body_updates'] > 0 and
                   initial['stats_updates'] > 0 and initial['final']['ticks'] > initial['initial']['ticks'],
                   'observer-base.json', f"body={initial['body_updates']}, stats={initial['stats_updates']}")
        refused = self.probe('anonymous-base', BASE_QUERIES)
        self.check('anonymous observer base refused', refused['status'] == 'rejected' and
                   'private' in refused.get('error', '').lower(), 'anonymous-base.json', refused.get('error', '')[:120])
        _, anonymous_token = self.probe('anonymous-connected', ['SELECT * FROM world'], capture_credential=True)
        ai = next(c for c in initial['final']['characters'] if c['ai'] and c['alive'] and c['stage'] >= 2 and c['kind'] == 'person')
        self.check('anonymous join', self.call('anonymous-connected', anonymous_token, 'join', ['ClientAnon']), 'reducers.json')
        self.call('anonymous-connected', anonymous_token, 'join', ['Again'], 'you already have a living character')
        second_code, second_body = V.http('/v1/identity', {})
        if second_code != 200:
            raise RuntimeError('could not mint second player identity')
        second = json.loads(second_body)
        self.secrets.append(second['token'])
        self.check('second player join', self.call('player-2', second['token'], 'join', ['ClientSecond']), 'reducers.json')
        players = self.probe('players', ['SELECT * FROM character'], admin_token)['final']['characters']
        own_ids = {c['name']: c['id'] for c in players if c['name'] in {'ClientAnon', 'ClientPrimary', 'ClientSecond'}}
        identities = [('anonymous-connected', anonymous_token, own_ids['ClientAnon']),
                      ('player-1', self.state['token'], own_ids['ClientPrimary']),
                      ('player-2', second['token'], own_ids['ClientSecond'])]
        for label, token, own in identities:
            self.call(label, token, 'join', ['Again'], 'you already have a living character')
            # join_as (sex-1): a bad sex is refused before anything else; a good one, like join,
            # makes nothing for someone who already plays.
            self.call(label, token, 'join_as', ['Again', 'x'], 'sex must be "f" or "m"')
            self.call(label, token, 'join_as', ['Again', 'f'], 'you already have a living character')
            for reducer, args in ADMIN.items():
                self.call(label, token, reducer, args, 'admin only')
            other = own_ids['ClientSecond'] if label != 'player-2' else own_ids['ClientPrimary']
            for reducer in MIND:
                for actor in [ai['id'], other]:
                    self.call(label, token, reducer, mind_args(reducer, actor, label), 'not your character')
                self.call(label, token, reducer, mind_args(reducer, own, label))
            for reducer in FAST:
                for actor in [ai['id'], other]:
                    self.call(label, token, reducer, mind_args(reducer, actor, label), 'not your character')
                self.call(label, token, reducer, mind_args(reducer, own, label), 'no fast re-plan was asked')
            for reducer, args in PLAYED_REFUSED.items():
                for actor in [ai['id'], other]:
                    self.call(label, token, reducer, args(actor), 'not your character')
                self.call(label, token, reducer, args(own), 'a person plays this character')
            for reducer, args in BODY.items():
                for actor in [ai['id'], other, own]:
                    self.call(label, token, reducer, args(actor), BODY_LAW)
            for actor in [ai['id'], other]:
                self.call(label, token, 'body_close', [actor], 'not your character')
            self.call(label, token, 'body_close', [own])
            for procedure, args in PROCEDURES.items():
                for actor in [ai['id'], other]:
                    self.call_procedure(label, token, procedure, args(actor, own), 'not your character')
                self.call_procedure(label, token, procedure, args(own, ai['id']))
            for reducer in ['tick', 'housekeeping']:
                self.call(label, token, reducer, [{'scheduled_id': 0, 'scheduled_at': {'Interval': 16667}}],
                          'No such procedure', expected_status=404)
            self.call(label, token, 'human_move', [1, 0, False])
            time.sleep(.1)
            self.call(label, token, 'human_move', [0, 0, False])
            self.call(label, token, 'human_act', ['{"wait":30}'])
            self.call(label, token, 'human_say', ['VERIFY_CLIENT_SPEECH_' + label, 0])
            time.sleep(2.1)
            self.call(label, token, 'human_speak', ['VERIFY_CLIENT_SPOKEN_' + label, 0, 'say'])
            self.call(label, token, 'human_speak', ['probe', 0, 'no_such_way'], 'no way of speaking called `no_such_way`')
            for reducer, args in PLAYER.items():
                refusal = 'gaze is disabled' if reducer == 'human_gaze' else None
                self.call(label, token, reducer, args, refusal)
        for reducer, args in ADMIN.items():
            self.call('anonymous-http-no-token', None, reducer, args, 'admin only')
        for reducer in MIND + FAST:
            self.call('anonymous-http-no-token', None, reducer, mind_args(reducer, ai['id'], 'anonymous'), 'not your character')
        for reducer, args in PLAYED_REFUSED.items():
            self.call('anonymous-http-no-token', None, reducer, args(ai['id']), 'not your character')
        for reducer, args in BODY.items():
            self.call('anonymous-http-no-token', None, reducer, args(ai['id']), BODY_LAW)
        self.call('anonymous-http-no-token', None, 'body_close', [ai['id']], 'not your character')
        for procedure, args in PROCEDURES.items():
            self.call_procedure('anonymous-http-no-token', None, procedure, args(ai['id'], 0), 'not your character')
        for reducer in ['tick', 'housekeeping']:
            self.call('anonymous-http-no-token', None, reducer, [{'scheduled_id': 0, 'scheduled_at': {'Interval': 16667}}],
                      'No such procedure', expected_status=404)
        for reducer, args in [('human_move', [0, 0, False]), ('human_act', ['{"wait":30}']), ('human_say', ['probe', 0]), ('human_speak', ['probe', 0, 'say'])] + list(PLAYER.items()):
            self.call('anonymous-http-no-token', None, reducer, args, 'you have no living character')
        self.call('anonymous-http-no-token', None, 'join', ['AnonHttp'])
        # join_as (sex-1): a fresh identity joins as a woman; its own sex reaches it through my_sex
        # alone, and the `sex` table stays refused to it (the visibility check below).
        third_code, third_body = V.http('/v1/identity', {})
        if third_code != 200:
            raise RuntimeError('could not mint a third player identity')
        third = json.loads(third_body)
        self.secrets.append(third['token'])
        self.call('player-3', third['token'], 'join_as', ['ClientThird', 'bad'], 'sex must be "f" or "m"')
        self.check('join_as joins', self.call('player-3', third['token'], 'join_as', ['ClientThird', 'f']), 'reducers.json')
        try:
            mine, error = self.sql_rows('SELECT * FROM my_sex', third['token']), ''
        except RuntimeError as e:
            mine, error = [], str(e)
        own_sex = self.probe('player-3-sex-table', ['SELECT * FROM sex'], third['token'])
        code, refused = V.http(f"/v1/database/{self.state['db']}/sql", 'SELECT * FROM sex', third['token'], raw=True)
        write(self.directory / 'my-sex.json', {'my_sex': mine, 'error': error, 'sex_table_subscription': own_sex['status'], 'sex_table_http': [code, refused[:200]]})
        self.check('join_as: my_sex is the player\'s own female body, and the sex table is refused to it',
                   not error and len(mine) == 1 and mine[0]['sex'] == 'female' and own_sex['status'] == 'rejected'
                   and 'private' in own_sex.get('error', '').lower() and code != 200,
                   'my-sex.json', f"my_sex {mine}, sex table {own_sex['status']} / HTTP {code}")
        self.check('reducer permission matrix', all(row['pass'] for row in self.matrix), 'reducers.json',
                   f'{len(self.matrix)} calls, {sum(not row["pass"] for row in self.matrix)} mismatches')
        # Attention cues (docs/ATTENTION.md): `mind_update` with cues was refused above for every
        # character not one's own; for one's own (a played character) it succeeds and keeps no cue.
        cues = self.probe('cues-owner', ['SELECT * FROM cue'], admin_token)['final']
        played_cues = [c for c in cues.get('cues', []) if c['actor'] in {own for _, _, own in identities}]
        self.check('a played character keeps no attention cues (mind_update from its player)', not played_cues and 'cues' in cues,
                   'cues-owner.json', f'{len(played_cues)} cue rows on played characters')
        effects = self.probe('reducer-effects', BASE_QUERIES + ['SELECT * FROM routine'], admin_token)['final']
        self.check('own mind and player effects', all(
            any(t['actor'] == own and t['reference'].startswith(label) for t in effects['thoughts']) and
            any(r['actor'] == own and r['name'] == 'client probe' for r in effects['routines']) and
            any(b['id'] == own and b['plan'] == 'your command' for b in effects['brains']) and
            any(r['kind'] == 'speech' and r['a'] == own and 'VERIFY_CLIENT_SPEECH' in r['text'] for r in effects['chronicle'])
            for label, _, own in identities), 'reducer-effects.json')
        actor = ai['id']
        queries = [f'SELECT * FROM experience WHERE observer = {actor}',
                   f'SELECT * FROM routine WHERE actor = {actor}',
                   f'SELECT s.* FROM routine_stat s JOIN routine r ON s.id = r.id WHERE r.actor = {actor}']
        inspected = self.probe('inspected-character', queries, admin_token, seconds=2)
        end = inspected['final']
        routines = {r['id'] for r in end['routines']}
        self.check('per-character queries', inspected['status'] == 'applied' and
                   len(end['experiences']) > 0 and len(routines) > 0 and
                   all(r['observer'] == actor for r in end['experiences']) and
                   all(r['actor'] == actor for r in end['routines']) and
                   len(end['routine_stats']) > 0 and all(r['id'] in routines for r in end['routine_stats']), 'inspected-character.json',
                   f'actor={actor}, experiences={len(end["experiences"])}, routines={len(routines)}')
        # Every private table is refused to an anonymous client (WebSocket and HTTP SQL), and
        # the scoped ones to a player too; the scoped ones are private only in a scoped build.
        visibility = []
        player_token = self.state['token']
        for table in PRIVATE + (SCOPED if scoped else []):
            subscription = self.probe('private-' + table, ['SELECT * FROM ' + table])
            code, error = V.http(f"/v1/database/{self.state['db']}/sql", 'SELECT * FROM ' + table, raw=True)
            okay = subscription['status'] == 'rejected' and 'private' in subscription['error'].lower() and code != 200 and 'private' in error.lower()
            row = {'table': table, 'subscription': subscription, 'http_status': code, 'http_error': error}
            if table in SCOPED + ['thought', 'belief', 'persona', 'mind_state', 'perceived', 'projected', 'presence', 'guest', 'rhythm', 'player', 'heard', 'law_change', 'sex', 'look', 'last_look', 'skill_use_event']:
                as_player = self.probe('private-player-' + table, ['SELECT * FROM ' + table], player_token)
                code, error = V.http(f"/v1/database/{self.state['db']}/sql", 'SELECT * FROM ' + table, player_token, raw=True)
                okay = okay and as_player['status'] == 'rejected' and 'private' in as_player['error'].lower() and code != 200
                row.update({'player_subscription': as_player, 'player_http_status': code})
            visibility.append({**row, 'pass': okay})
        write(self.directory / 'visibility.json', visibility)
        self.check('private table visibility', all(v['pass'] for v in visibility), 'visibility.json',
                   f'{len(visibility)} tables ({self.mode} build)')
        # What a client reads to show a fire burning and a shared stock (2026-11-11, goods-1):
        # `structure.lit_until_ms` and `resource_node.pool` are public in every build, while the
        # inventory a fire's fuel would otherwise be is private when scoped.
        try:
            fires, stocks, error = self.sql_rows('SELECT id, kind, lit_until_ms FROM structure'), self.sql_rows('SELECT id, kind, pool FROM resource_node'), ''
        except RuntimeError as e:
            fires, stocks, error = [], [], str(e)
        write(self.directory / 'fire-signal.json', {'error': error, 'structures': fires[:20], 'resource_nodes': stocks[:20], 'counts': [len(fires), len(stocks)]})
        self.check('fire and shared-stock signals public to anonymous SQL', not error and fires and stocks and
                   all('lit_until_ms' in r for r in fires) and all('pool' in r for r in stocks), 'fire-signal.json', error[:120])
        # The minds' thoughts, raw replies included, never reach a client without the owner's token.
        leaked = self.probe('privacy-thought', ['SELECT * FROM thought'])
        self.check('anonymous thought privacy', leaked['status'] == 'rejected' and 'private' in leaked.get('error', '').lower(),
                   'privacy-thought.json')
        owner_thoughts = self.probe('owner-thought', ['SELECT * FROM thought'], admin_token)['final']['thoughts']
        if len({t['actor'] for t in owner_thoughts if t['detail'].startswith('VERIFY_CLIENT_RAW_')}) < 3:
            self.check('thought fixture coverage', False, 'owner-thought.json', 'fewer than three scripted raw markers')
        if scoped:
            leaked = self.probe('privacy-experience', ['SELECT * FROM experience'])
            self.check('anonymous experience privacy', leaked['status'] == 'rejected' and 'private' in leaked.get('error', '').lower(),
                       'privacy-experience.json')
        else:
            # The open build (LIVING_PERCEPTION=open, diagnostics) makes these tables public (docs/PERCEPTION.md).
            leaked = self.probe('privacy-experience', ['SELECT * FROM experience'])
            observable = leaked['status'] == 'applied' and len({e['observer'] for e in leaked['final']['experiences']}) > 1
            self.check('KNOWN ISSUE anonymous experience privacy (open build)', leaked['status'] == 'rejected', 'privacy-experience.json',
                       'denied' if leaked['status'] == 'rejected' else 'exposes foreign rows' if observable else 'no foreign rows', known=True)
            compat = self.probe('open-build-tables', ['SELECT * FROM ' + t for t in SCOPED])
            self.check('open build: the game client tables are public', compat['status'] == 'applied', 'open-build-tables.json')
        views = {}
        setup = subprocess.run([str(HARNESS), 'call', '--run', self.state['run'],
                                'set_behavior', json.dumps([actor, '{"think":"verify-client view fixture"}']),
                                '--as-admin'], capture_output=True, text=True, timeout=30)
        (self.directory / 'admin-scene-setup.log').write_text(V.redact(setup.stdout + setup.stderr, self.secrets))
        if setup.returncode:
            raise RuntimeError('admin set_behavior failed; see admin-scene-setup.log')
        views['admin'] = self.probe('view-admin', ['SELECT * FROM my_deliberations'], admin_token, seconds=55, until_actor=actor)
        view = views['admin']
        self.check('admin own deliberations', view['status'] == 'applied' and len(view['final']['deliberations']) > 0 and
                   all(d['controller'] == view['identity'] for d in view['final']['deliberations']) and
                   any(d['actor'] == actor for d in view['final']['deliberations']), 'view-admin.json')
        for label, token, _ in identities:
            views[label] = self.probe('view-' + label, ['SELECT * FROM my_deliberations'], token, seconds=1)
        views['anonymous'] = self.probe('view-anonymous', ['SELECT * FROM my_deliberations'])
        self.check('player and anonymous views empty', all(v['status'] == 'applied' and
                   v['final']['counts']['my_deliberations'] == 0 for label, v in views.items() if label != 'admin'), 'view-*.json')
        if 'admin' in views:
            retained = self.probe('view-admin-after-players', ['SELECT * FROM my_deliberations'], admin_token)
            self.check('view filtering with foreign requests present',
                       len(views['admin']['final']['deliberations']) > 0 and
                       len(retained['final']['deliberations']) > 0 and
                       all(v['final']['counts']['my_deliberations'] == 0
                           for label, v in views.items() if label != 'admin'),
                       'view-*.json', 'admin requests exist before and after empty foreign views')
        # Combat (docs/COMBAT.md): each player's refused strike is told to that player
        # only; anonymous sees no feed; uses are scoped to the caller's characters; the
        # fighter and skill_card tables are public.
        # Feed rows live 4 s: refuse a strike for each player now (the matrix's are long gone).
        for label, token, _ in identities:
            self.call(label, token, 'use_skill', ['strike', 0, 0.0, 0.0])
        combat = {label: self.probe('combat-' + label, ['SELECT * FROM my_combat', 'SELECT * FROM my_skill_uses'], token, seconds=1)
                  for label, token, _ in identities}
        combat['anonymous'] = self.probe('combat-anonymous', ['SELECT * FROM my_combat', 'SELECT * FROM my_skill_uses'])
        owners = {label: own for label, _, own in identities}
        self.check('combat feed scoped to its viewer', all(
            v['status'] == 'applied' and len(v['final']['combat']) > 0 and
            all(r['viewer'] == v['identity'] for r in v['final']['combat']) and
            any(r['kind'] == 9 and r['actor'] == owners[label] for r in v['final']['combat'])
            for label, v in combat.items() if label != 'anonymous') and
            combat['anonymous']['status'] == 'applied' and not combat['anonymous']['final']['combat'], 'combat-*.json',
            ', '.join(f"{label} {len(v['final']['combat'])}" for label, v in combat.items()))
        self.check('skill uses scoped to own characters', all(
            len(v['final']['skill_uses']) > 0 and all(u['actor'] == owners[label] for u in v['final']['skill_uses']) and
            any(u['skill'] == 'strike' and u['accepted_ms'] == 0 and 'refused' in u['outcome'] for u in v['final']['skill_uses'])
            for label, v in combat.items() if label != 'anonymous') and not combat['anonymous']['final']['skill_uses'], 'combat-*.json')
        # Town life (docs/TOWN_LIFE.md): what others see a character doing, the cards that
        # name its codes, and the weather are public; housekeeping writes the weather row.
        town = self.probe('town-public', ['SELECT * FROM act_card', 'SELECT * FROM weather'] + ([] if scoped else ['SELECT * FROM doing']))
        self.check('act_card and weather are public' + ('' if scoped else ', and doing (open build)'), town['status'] == 'applied' and
                   town['final']['counts']['act_card'] >= 5 and town['final']['counts']['weather'] == 1, 'town-public.json',
                   f"act_card {town['final']['counts']['act_card']}, doing {town['final']['counts']['doing']}, weather {town['final']['counts']['weather']}")
        speech = self.probe('speech-card-public', ['SELECT * FROM speech_card'])
        self.check('speech_card is public (the ways of speaking)', speech['status'] == 'applied' and speech['final']['counts']['speech_card'] >= 1,
                   'speech-card-public.json', f"speech_card {speech['final']['counts']['speech_card']}")
        public = self.probe('combat-public', ['SELECT * FROM skill_card'] + ([] if scoped else ['SELECT * FROM fighter']))
        self.check('skill_card is public' + ('' if scoped else ', and fighter (open build)'), public['status'] == 'applied' and
                   public['final']['counts']['skill_card'] >= 6, 'combat-public.json',
                   f"fighter {public['final']['counts']['fighter']}, skill_card {public['final']['counts']['skill_card']}")
        cards = {c['skill']: c for c in public['final']['perception'].get('skill_cards', [])}
        self.check('skill_card names each cost\'s pool: breath (stamina) for the body\'s moves, focus for fire and healing hands',
                   cards and all(cards[k]['pool'] == 'stamina' for k in ('strike', 'bowshot', 'dodge', 'jump', 'block') if k in cards) and
                   all(cards[k]['pool'] == 'focus' for k in ('firebolt', 'heal') if k in cards) and cards.get('dodge', {}).get('cost') == 20.0,
                   'combat-public.json', {k: (c['pool'], c['cost']) for k, c in cards.items()})
        self.perception(identities, admin_token)
        self.presence(identities, admin_token)
        drop_file = self.directory / 'drop-request'
        drop_file.unlink(missing_ok=True)
        with DropProxy(drop_file) as proxy:
            reconnect = self.probe('reconnect', BASE_QUERIES + queries, admin_token, seconds=4,
                                   uri=f'http://127.0.0.1:{proxy.port}', drop_file=drop_file)
            first, second_round = reconnect['rounds']
            self.check('connection drop and resubscribe', proxy.drops == 1 and proxy.accepted == 2 and
                       first['disconnect'] is not None and second_round['status'] == 'applied' and
                       second_round['body_updates'] > 0 and second_round['stats_updates'] > 0 and
                       second_round['final']['ticks'] > first['final']['ticks'] and
                       second_round['final']['counts']['experience'] > 0,
                       'reconnect.json', f'drops={proxy.drops}, connections={proxy.accepted}')
        self.ad_hoc_check()
        self.save()

    def terrain(self):
        """The map's tiles from `terrain_chunk` (public)."""
        world = self.sql_rows('SELECT width, height FROM world')[0]
        w, h = world['width'], world['height']
        tiles = bytearray(w * h)
        for row in self.sql_rows('SELECT * FROM terrain_chunk'):
            data = row['tiles']
            data = bytes.fromhex(data.removeprefix('0x')) if isinstance(data, str) else bytes(data)
            cx, cy = row['id'] & 0xFFFF, row['id'] >> 16
            for k, t in enumerate(data):
                x, y = cx * 16 + k % 16, cy * 16 + k // 16
                if x < w and y < h:
                    tiles[y * w + x] = t
        return w, h, tiles

    def sql_rows(self, query, token=None):
        code, body = V.http(f"/v1/database/{self.state['db']}/sql", query, token, raw=True)
        if code != 200:
            raise RuntimeError(f'sql {query}: {code} {body[:300]}')
        res = json.loads(body)[-1]
        names = [e['name'].get('some', '?') for e in res['schema']['elements']]
        return [dict(zip(names, r)) for r in res['rows']]

    def sight_spots(self):
        """Tile centres for the perception checks, found on this world's own map:
        an open pair 3 tiles apart with nothing opaque between; a far point 20-30 tiles from
        the first; and a pair at most 4 tiles apart on one axis with only rock or wall
        between (within even night sight, 6 tiles, so only the wall hides)."""
        w, h, tiles = self.terrain()
        at = lambda x, y: tiles[y * w + x] if 0 <= x < w and 0 <= y < h else 4
        walk = lambda x, y: at(x, y) not in UNWALKABLE
        spots = {}
        for y in range(2, h - 2):
            for x in range(2, w - 32):
                if 'field' not in spots and all(walk(x + i, y + d) for i in range(6) for d in (-1, 0, 1)):
                    spots['field'] = [(x + .5, y + .5), (x + 5.5, y + .5)]
                if 'open' not in spots and all(walk(x + i, y) for i in range(4)):
                    far = next((x + d for d in range(20, 31) if walk(x + d, y)), None)
                    if far is not None:
                        spots['open'] = [(x + .5, y + .5), (x + 3.5, y + .5)]
                        spots['far'] = (far + .5, y + .5)
                if 'wall' not in spots:
                    for dx, dy in [(1, 0), (0, 1)]:
                        for gap in (1, 2, 3):
                            bx, by = x + (gap + 1) * dx, y + (gap + 1) * dy
                            if walk(x, y) and walk(bx, by) and all(at(x + i * dx, y + i * dy) in OPAQUE for i in range(1, gap + 1)):
                                spots['wall'] = [(x + .5, y + .5), (bx + .5, by + .5)]
                                spots['wall_tiles'] = [at(x + i * dx, y + i * dy) for i in range(1, gap + 1)]
                                break
                        if 'wall' in spots:
                            break
                if 'open' in spots and 'wall' in spots and 'field' in spots:
                    return spots
        raise RuntimeError(f'no sight-check geometry on this map: found {sorted(spots)}')

    def perception(self, identities, admin_token):
        """What a player receives is what its character perceives now, and its own state."""
        # Own state: only this identity's characters' rows.
        admin_identity = (lambda v: (v[0] if isinstance(v, list) else v).lower().removeprefix('0x'))(self.sql_admin('SELECT admin FROM world')[0]['admin'])
        own = {}
        for label, token, _ in identities:
            # With seen_characters: my_earshot's hearers are held to it (the `earshot` law is on as
            # shipped since earshot-on; while it was off the row was empty and the check vacuous).
            own[label] = self.probe('own-' + label, ['SELECT * FROM ' + v for v in OWN + ['seen_characters']], token, seconds=1)
        own['anonymous'] = self.probe('own-anonymous', ['SELECT * FROM ' + v for v in OWN + SEEN])

        def scoped_to_self(label, v):
            p = v['final']['perception']
            mine = {c['id'] for c in p['my_characters']}
            # my_characters is the character the person plays now: one row.
            return (v['status'] == 'applied' and len(mine) == 1 and all(c['controller'] == v['identity'] and not c['ai'] for c in p['my_characters'])
                    and set(p['my_body']) == mine and set(p['my_fighter']) <= mine and set(p['my_doing']) <= mine
                    and p['my_vitals'] and set(p['my_vitals']) <= mine and {e['observer'] for e in p['my_experience']} <= mine
                    # Lived by the person, or by the world's minds while the person was away.
                    and all(e['controller'].lower().removeprefix('0x') in (v['identity'].lower().removeprefix('0x'), admin_identity) for e in p['my_experience'])
                    and set(p['my_places']) <= mine and set(p['my_inventory']) <= mine and set(p['my_know_how']) <= mine
                    # Offers to or from my character; incoming exactly when addressed to me.
                    and all((o['to'] in mine) == o['incoming'] and (o['from'] in mine or o['to'] in mine) for o in p['my_offers'])
                    # Kin of my character: valid relation roles, never itself.
                    and all(k['relation'] in ('parent', 'child', 'partner') and k['id'] not in mine for k in p['my_kin'])
                    # Bond offers to or from my character; incoming exactly when addressed to me.
                    and all((o['to'] in mine) == o['incoming'] and (o['from'] in mine or o['to'] in mine) for o in p['my_bond_offers'])
                    # My community: at most one row, with a non-empty name.
                    and len(p['my_community']) <= 1 and all(isinstance(c['name'], str) and c['name'] for c in p['my_community'])
                    # Who heard my lines: only my own lines (docs/COMMUNICATION.md §6).
                    and {h['speaker'] for h in p['my_heard']} <= mine
                    # My senses: exactly one row, my character's, with the law's sight and hearing.
                    and [s['id'] for s in p['my_senses']] == sorted(mine) and all(s['sight'] > 0 and s['hearing'] > 0 for s in p['my_senses'])
                    and not p['my_senses_v_2']  # Gaze ships disabled.
                    # My earshot: at most one row, my character's, naming only people my character sees.
                    and {r['id'] for r in p['my_earshot']} <= mine and all(set(h for w in r['ways'] for h in w['hearers']) <= set(p['seen_characters']) for r in p['my_earshot'])
                    # My outcomes: only my character's, each keyed by a line of my_experience.
                    and {o['observer'] for o in p['my_act_outcomes']} <= mine
                    # Whom my character knows by name (owner-known): itself among them, names only.
                    and mine <= {k['id'] for k in p['my_known_names']} and all(isinstance(k['name'], str) and k['name'] for k in p['my_known_names'])
                    # My body sex (sex-1): one row, my character's, "female" or "male".
                    and [r['id'] for r in p['my_sex']] == sorted(mine) and all(r['sex'] in ('female', 'male') for r in p['my_sex'])
                    # What my character saw inside stores (perception parity): only my character's rows.
                    and set(p['my_seen_stores']) <= mine)
        anonymous = own['anonymous']['final']['perception']
        spoke = {l: v['final']['perception']['my_heard'] for l, v in own.items() if l != 'anonymous'}
        # Breath and focus (docs/STAMINA.md): each player's own row carries the pools, rested
        # and full at join; the anonymous client gets none. The cards name each cost's pool.
        rows = {l: v['final']['perception'].get('my_vitals_rows', []) for l, v in own.items()}
        pooled = lambda r: (0 < r['stamina_max'] <= 120 and 0 <= r['stamina'] <= r['stamina_max'] + 1e-3 and 0 < r['focus_max'] and
                            0 <= r['focus'] <= r['focus_max'] + 1e-3 and isinstance(r['stamina_from_ms'], int) and isinstance(r['focus_from_ms'], int))
        moving = [r for l, v in own.items() if l != 'anonymous' for r in v['final']['perception'].get('running', [])]
        self.check('my_body and seen_bodies carry running (a bool, with the motion)', moving and all(isinstance(r['running'], bool) for r in moving), 'own-*.json',
                   f"{len(moving)} rows, {sum(r['running'] for r in moving)} running")
        self.check('my_vitals carries breath and focus (stamina, stamina_max, stamina_rate, stamina_from_ms, the same for focus) for my character only',
                   all(rs and all(pooled(r) for r in rs) for l, rs in rows.items() if l != 'anonymous') and not rows['anonymous'], 'own-*.json',
                   {l: rs for l, rs in rows.items()})

        self.check('my_heard holds each player\'s own lines, and none for an anonymous client', all(spoke.values()) and not anonymous['my_heard'], 'own-*.json',
                   ', '.join(f"{l}: {len(v)} lines" for l, v in spoke.items()))
        self.check('own-state views return only my characters\' rows', all(scoped_to_self(l, v) for l, v in own.items() if l != 'anonymous') and
                   own['anonymous']['status'] == 'applied' and not any(anonymous[k] for k in OWN + SEEN), 'own-*.json',
                   ', '.join(f"{l}: {len(v['final']['perception']['my_experience'])} experiences, {len(v['final']['perception']['my_inventory'])} items"
                             for l, v in own.items() if l != 'anonymous'))
        # Spatial perception: two players placed by the admin on this world's own map.
        spots = self.sight_spots()
        (_, t1, me), (_, t2, other) = identities[1], identities[2]
        steps = []

        def scene(step, a, b):
            for who, at in [(me, a), (other, b)]:
                if not self.call('admin-place', admin_token, 'place_at', [who, at[0], at[1]]):
                    raise RuntimeError(f'place_at #{who} failed; see reducers.json')
            # Each player's perceived set is worked out every 200 ms.
            time.sleep(1.0)
            seen = {}
            for who, token in [(me, t1), (other, t2)]:
                v = self.probe(f'sight-{step}-{who}', ['SELECT * FROM ' + t for t in SEEN + ['my_body']], token, seconds=0)
                seen[who] = v['final']['perception']
            steps.append({'step': step, 'positions': {me: a, other: b}, 'seen': seen})
            write(self.directory / 'sight.json', {'spots': spots, 'steps': steps, 'players': [me, other]})
            return seen

        sees = lambda p, who: {t: who in p[t] for t in ['seen_bodies', 'seen_characters']}
        near = scene('in-sight', *spots['open'])
        self.check('in sight: both players receive each other\'s body and character', all(sees(near[me], other).values()) and
                   # Its own body comes through my_body, not as a copy in seen_bodies.
                   all(sees(near[other], me).values()) and near[me]['my_body'] == [me] and near[other]['my_body'] == [other]
                   and me not in near[me]['seen_bodies'] and other not in near[other]['seen_bodies'],
                   'sight.json', f"3 tiles apart at {spots['open'][0]}")
        # What a player perceives of another is the `perceived_of` projection: no controller,
        # home, parents or cause of death, and a stranger's name only once it is known.
        code, body = V.http(f"/v1/database/{self.state['db']}/sql", 'SELECT * FROM seen_characters', t1, raw=True)
        res = json.loads(body)[-1] if code == 200 else {'schema': {'elements': []}, 'rows': []}
        cols = [e['name'].get('some', '?') for e in res['schema']['elements']]
        rows = [dict(zip(cols, r)) for r in res['rows']]
        write(self.directory / 'seen-characters.json', {'columns': cols, 'rows': rows})
        theirs = next((r for r in rows if r['id'] == other), None)
        self.check('seen_characters is the projection: no controller, home or parents; a stranger by label',
                   code == 200 and theirs and not {'controller', 'ai', 'home_x', 'home_y', 'parent_a', 'parent_b', 'cause'} & set(cols)
                   and theirs['name'] == '' and theirs['label'] and theirs['hp'] < 0, 'seen-characters.json', f"columns {cols}; other {theirs and theirs['label']}")
        self.offers(identities, admin_token, me, other, t1, t2)
        self.bond_offers_and_community(identities, admin_token, me, other, t1, t2)
        self.seen_pasture(identities, admin_token, me)
        far = scene('beyond-sight', spots['open'][0], spots['far'])
        gone = lambda s, a, b: not any(b in s[a][t] for t in SEEN)
        self.check('beyond sight: no body, character, fighter or doing row', gone(far, me, other) and gone(far, other, me), 'sight.json',
                   f"{spots['far'][0] - spots['open'][0][0]:.0f} tiles apart")
        hidden = scene('behind-wall', *spots['wall'])
        self.check('behind a wall or rock: no body, character, fighter or doing row', gone(hidden, me, other) and gone(hidden, other, me), 'sight.json',
                   f"{abs(spots['wall'][1][0] - spots['wall'][0][0]) + abs(spots['wall'][1][1] - spots['wall'][0][1]):.0f} tiles apart across tiles {spots['wall_tiles']}")

        self.field_of_view(spots, admin_token, (me, t1), (other, t2))

    def offers(self, identities, admin_token, me, other, t1, t2):
        """`my_offers`: an offer reaches its addressee (incoming) and its maker (outgoing) and
        no one else; anonymous receives none; `trade_offer` itself stays private."""
        self.call('admin-grant', admin_token, 'grant_items', [me, 'berries', 2])
        self.call('player-1', t1, 'human_act', [json.dumps({'do': 'offer', 'target': {'id': other}, 'item': 'berries', 'qty': 1, 'want': 'wood', 'want_qty': 1})])
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and not [r for r in self.sql_admin('SELECT * FROM trade_offer') if r['from'] == me and r['to'] == other]:
            time.sleep(0.5)
        got = {}
        for label, token, _ in identities:
            got[label] = self.probe('offers-' + label, ['SELECT * FROM my_offers'], token, seconds=1)
        got['anonymous'] = self.probe('offers-anonymous', ['SELECT * FROM my_offers'])
        rows = {l: v['final']['perception']['my_offers'] if v['status'] == 'applied' else None for l, v in got.items()}
        write(self.directory / 'offers.json', rows)
        key = lambda o: (o['from'], o['to'], o['incoming'], o['give_item'], o['want_item'])
        mine = [key(o) for o in rows['player-1'] or []]
        theirs = [key(o) for o in rows['player-2'] or []]
        self.check('my_offers: the maker reads its offer as outgoing, the addressee as incoming, no one else any',
                   mine == [(me, other, False, 'berries', 'wood')] and theirs == [(me, other, True, 'berries', 'wood')]
                   and rows['anonymous-connected'] == [] and rows['anonymous'] == []
                   and all(o['until_ms'] > 0 for o in rows['player-1'] + rows['player-2']),
                   'offers.json', f"player-1 {mine}, player-2 {theirs}, ClientAnon {rows['anonymous-connected']}, anonymous {rows['anonymous']}")

    def bond_offers_and_community(self, identities, admin_token, me, other, t1, t2):
        """`my_bond_offers` and `my_community`: a courting offer reaches its maker (outgoing) and
        addressee (incoming) and no one else; a founded community reaches its member and no one
        else; anonymous receives none of either (`bond_offer`, `community`, `membership` private)."""
        self.call('player-1', t1, 'human_act', [json.dumps({'do': 'conceive', 'target': {'id': other}})])
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and not [r for r in self.sql_admin('SELECT * FROM bond_offer') if r['from'] == me and r['to'] == other]:
            time.sleep(0.5)
        got = {}
        for label, token, _ in identities:
            got[label] = self.probe('bond-offers-' + label, ['SELECT * FROM my_bond_offers'], token, seconds=1)
        got['anonymous'] = self.probe('bond-offers-anonymous', ['SELECT * FROM my_bond_offers'])
        rows = {l: v['final']['perception']['my_bond_offers'] if v['status'] == 'applied' else None for l, v in got.items()}
        write(self.directory / 'bond-offers.json', rows)
        key = lambda o: (o['from'], o['to'], o['incoming'])
        mine = [key(o) for o in rows['player-1'] or []]
        theirs = [key(o) for o in rows['player-2'] or []]
        self.check('my_bond_offers: the maker reads its offer as outgoing, the addressee as incoming, no one else any',
                   mine == [(me, other, False)] and theirs == [(me, other, True)]
                   and rows['anonymous-connected'] == [] and rows['anonymous'] == []
                   and all(o['at_ms'] > 0 for o in rows['player-1'] + rows['player-2']),
                   'bond-offers.json', f"player-1 {mine}, player-2 {theirs}, ClientAnon {rows['anonymous-connected']}, anonymous {rows['anonymous']}")

        # `my_community`: player-1 founds a community; only player-1 receives the row.
        self.call('player-1', t1, 'human_act', [json.dumps({'do': 'found', 'text': 'VerifyClan'})])
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and not [r for r in self.sql_admin('SELECT * FROM membership') if r['member'] == me]:
            time.sleep(0.5)
        cgot = {}
        for label, token, _ in identities:
            cgot[label] = self.probe('community-' + label, ['SELECT * FROM my_community'], token, seconds=1)
        cgot['anonymous'] = self.probe('community-anonymous', ['SELECT * FROM my_community'])
        crows = {l: v['final']['perception']['my_community'] if v['status'] == 'applied' else None for l, v in cgot.items()}
        write(self.directory / 'community.json', crows)
        c1 = crows['player-1'] or []
        self.check('my_community: the founder reads its own community, no one else any',
                   len(c1) == 1 and c1[0]['name'] == 'VerifyClan' and c1[0]['founder'] == me and c1[0]['since_ms'] > 0
                   and crows['player-2'] == [] and crows['anonymous-connected'] == [] and crows['anonymous'] == [],
                   'community.json', f"player-1 {c1}, player-2 {crows['player-2']}, ClientAnon {crows['anonymous-connected']}, anonymous {crows['anonymous']}")

    def seen_pasture(self, identities, admin_token, me):
        """`seen_pasture` (perception parity): each player's rows are exactly the private `pasture`
        rows of the map chunks within its sight of its body (`living_rules::map::chunks_around` with
        its `my_senses` sight), what a graph's `nearest grass` reads from there; anonymous gets none;
        `pasture` stays private. A deer grazes on grass beside player-1 first, so a row exists in
        its sight."""
        w, h, tiles = self.terrain()
        b = self.sql_admin(f'SELECT x, y FROM body WHERE id = {me}')[0]
        grass = sorted(((x + .5, y + .5) for y in range(max(0, int(b['y']) - 8), min(h, int(b['y']) + 9))
                        for x in range(max(0, int(b['x']) - 8), min(w, int(b['x']) + 9)) if tiles[y * w + x] in (0, 1)),
                       key=lambda p: math.dist(p, (b['x'], b['y'])))
        deer = next((c['id'] for c in self.sql_admin("SELECT id, alive FROM character WHERE kind = 'deer'") if c['alive']), None)
        grazed = None
        if grass and deer is not None:
            self.call('admin-place', admin_token, 'place_at', [deer, grass[0][0], grass[0][1]])
            self.call('admin-graph', admin_token, 'set_behavior', [deer, json.dumps({'first': [{'do': 'graze'}, {'wait': 1}]})])
            d = self.sql_admin(f'SELECT x, y FROM body WHERE id = {deer}')[0]
            grazed = (int(d['y']) // 16) << 16 | (int(d['x']) // 16)
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline and not self.sql_admin(f'SELECT chunk FROM pasture WHERE chunk = {grazed}'):
                time.sleep(0.5)
            self.call('admin-graph', admin_token, 'set_behavior', [deer, json.dumps({'wait': 120})])

        def around(x, y, r):
            lo_x, hi_x = int(max(x - r, 0.0)) // 16, int(max(x + r, 0.0)) // 16
            lo_y, hi_y = int(max(y - r, 0.0)) // 16, int(max(y + r, 0.0)) // 16
            return {cy << 16 | cx for cy in range(lo_y, hi_y + 1) for cx in range(lo_x, hi_x + 1)}

        rows = {}
        for label, token, own in identities:
            v = self.probe('seen-pasture-' + label, ['SELECT * FROM seen_pasture'], token, seconds=1)
            rows[label] = v['final']['perception']['seen_pasture'] if v['status'] == 'applied' else None
        v = self.probe('seen-pasture-anonymous', ['SELECT * FROM seen_pasture'])
        rows['anonymous'] = v['final']['perception']['seen_pasture'] if v['status'] == 'applied' else None
        truth = {r['chunk']: r for r in self.sql_admin('SELECT * FROM pasture')}
        want = {}
        for label, token, own in identities:
            body = self.sql_admin(f'SELECT x, y FROM body WHERE id = {own}')[0]
            senses = self.sql_admin(f'SELECT sight FROM character_senses WHERE id = {own}')
            want[label] = sorted(c for c in around(body['x'], body['y'], senses[0]['sight'] if senses else 16.0) if c in truth)
        got = {l: sorted(r['chunk'] for r in v or []) for l, v in rows.items()}
        same = lambda r: abs(r['amount'] - truth[r['chunk']]['amount']) < 1e-3 and abs(r['max'] - truth[r['chunk']]['max']) < 1e-3 and r['at_ms'] == truth[r['chunk']]['at_ms']
        write(self.directory / 'seen-pasture.json', {'grazed': grazed, 'rows': rows, 'want': want, 'pasture_rows': len(truth)})
        self.check('seen_pasture: each player reads exactly the pasture rows of the chunks within its sight, as they are; anonymous none',
                   all(got[l] == want[l] for l in want) and grazed in got['player-1'] and rows['anonymous'] == []
                   and all(same(r) for l in want for r in rows[l] or []),
                   'seen-pasture.json', f"grazed chunk {grazed}; got {got}; want {want}")

    def field_of_view(self, spots, admin_token, mine, theirs):
        """Sight that depends on facing (docs/PERCEPTION.md, "The field of view"), switched on by
        the admin's `set_world_law`: two players 5 m apart on open ground. Facing away, the
        other is not in my perceived set and comes as a `heard_sounds` row with no id; facing it,
        it is seen; at the field's edge it is kept by the margin once seen, not taken afresh."""
        (me, t1), (other, t2) = mine, theirs
        a, b = spots['field']
        steps = []

        def face(token, at, deg):
            """Turn so that the other (east of me) lies `deg` degrees off facing."""
            h = math.radians(-deg)
            self.call('player-face', token, 'human_act', [json.dumps({'do': 'face', 'target': {'at': [at[0] + 4 * math.cos(h), at[1] + 4 * math.sin(h)]}})])
            time.sleep(1.6)

        def look(step):
            v = self.probe(f'field-{step}', ['SELECT * FROM ' + t for t in SEEN + ['heard_sounds']], t1, seconds=0)
            got = v['final']['perception']
            steps.append({'step': step, 'seen': got})
            write(self.directory / 'field.json', {'spots': spots['field'], 'steps': steps, 'players': [me, other]})
            return got

        for who, at in [(me, a), (other, b)]:
            self.call('admin-place', admin_token, 'place_at', [who, at[0], at[1]])
        try:
            switched = self.call('admin-law', admin_token, 'set_world_law', ['fov_on', 'true'])
            face(t1, a, 180)
            away = look('facing-away')
            heard = [h for h in away['heard_sounds'] if h['bearing'] == 2]
            self.check('field on, facing away: the other is not in my perceived set', switched and other not in away['seen_bodies'] and other not in away['seen_characters'],
                       'field.json', f"5 m behind; seen {away['seen_bodies']}")
            self.check('heard_sounds: the other as a sound to the east, near, with no id', len(heard) == 1 and heard[0]['kind'] == 'person' and heard[0]['band'] == 0
                       and set(heard[0]) == {'key', 'kind', 'bearing', 'band'} and int(heard[0]['key']) not in (me, other), 'field.json', f'{away["heard_sounds"]}')
            face(t1, a, 0)
            ahead = look('facing')
            self.check('field on, facing it: seen, and no longer heard', other in ahead['seen_bodies'] and other in ahead['seen_characters'] and not [h for h in ahead['heard_sounds'] if h['bearing'] == 2],
                       'field.json', f"seen {ahead['seen_bodies']}; heard {ahead['heard_sounds']}")
            face(t1, a, 45)
            face(t1, a, 75)
            kept = look('edge-kept')
            face(t1, a, 100)
            face(t1, a, 75)
            fresh = look('edge-fresh')
            self.check('the field\'s edge: kept at 75 degrees once seen (margin), not seen afresh there', other in kept['seen_bodies'] and other not in fresh['seen_bodies'],
                       'field.json', f"kept {other in kept['seen_bodies']}, fresh {other in fresh['seen_bodies']}")
        finally:
            self.call('admin-law', admin_token, 'set_world_law', ['fov_on', 'false'])
        time.sleep(2.5)  # heard rows linger `heard_linger_s` (2 s)
        off = look('off-again')
        self.check('field off again: seen all round, nothing heard', other in off['seen_bodies'] and not off['heard_sounds'], 'field.json', f"seen {off['seen_bodies']}")

    def sql_admin(self, q):
        code, body = V.http(f"/v1/database/{self.state['db']}/sql", q, V.admin_token(), raw=True)
        if code != 200:
            raise RuntimeError(f'admin sql {q}: {code} {body}')
        res = json.loads(body)[-1]
        names = [e['name'].get('some', '?') for e in res['schema']['elements']]
        return [dict(zip(names, r)) for r in res['rows']]

    def presence(self, identities, admin_token):
        """Presence follows the person's connections exactly (client_connected and
        client_disconnected, several at once included); when the last one has been closed for
        the `takeover_s` law the world's minds control the character, and a new connection
        hands it back at once. Presence itself is private."""
        _, token, me = identities[2]
        row = lambda: self.sql_admin(f'SELECT * FROM presence WHERE id = {me}')[0]
        who = lambda: self.sql_admin(f'SELECT ai, controller FROM character WHERE id = {me}')[0]
        admin = self.sql_admin('SELECT admin FROM world')[0]['admin']
        record = {'steps': []}

        def step(name):
            r, c = row(), who()
            record['steps'].append({'step': name, 'at': time.time(), 'presence': r, 'character': c})
            write(self.directory / 'presence.json', record)
            return r, c

        # Wait for any earlier HTTP call's connection to be gone.
        time.sleep(1.0)
        held = []

        def hold(name, secs):
            t = threading.Thread(target=lambda: held.append(self.probe(name, ['SELECT * FROM my_characters'], token, seconds=secs)), daemon=True)
            t.start()
            return t

        def settle(n, secs=15.0):
            # A probe's hold counts from its own start, and starting one takes seconds on a busy
            # host: wait for the count rather than for a fixed time (it stays wrong only if
            # presence is wrong).
            deadline = time.monotonic() + secs
            while time.monotonic() < deadline and row()['connections'] != n:
                time.sleep(0.25)

        one = hold('presence-one', 30)
        settle(1)
        r1, _ = step('one connection')
        two = hold('presence-two', 6)
        settle(2)
        r2, _ = step('two connections')
        two.join(timeout=30)
        settle(1)
        r3, _ = step('one closed')
        one.join(timeout=40)
        settle(0)
        r4, c4 = step('both closed')
        self.check('presence counts each open connection of the person', r1['present'] and r1['connections'] == 1 and r2['connections'] == 2 and r3['present'] and r3['connections'] == 1,
                   'presence.json', f"{r1['connections']} → {r2['connections']} → {r3['connections']}")
        self.check('presence ends when the last connection closes (a takeover is pending)', not r4['present'] and r4['connections'] == 0 and not r4['ai'] and r4['takeover_ms'] < 2**63 and not c4['ai'],
                   'presence.json', f"present={r4['present']}, takeover in {(r4['takeover_ms'] - r4['changed_ms']) / 1000:.0f} s")
        deadline = time.monotonic() + 45
        while time.monotonic() < deadline and not row()['ai']:
            time.sleep(1.0)
        r5, c5 = step('taken over')
        self.check('after takeover_s with no connection the world\'s minds control the character', r5['ai'] and c5['controller'] == admin,
                   'presence.json', f"ai={c5['ai']}, controller is the admin: {c5['controller'] == admin}")
        back = self.probe('presence-back', ['SELECT * FROM my_characters'], token, seconds=1)
        mine = [c['id'] for c in back['final']['perception']['my_characters']] if back['status'] == 'applied' else []
        hexid = lambda v: (v[0] if isinstance(v, list) else v).lower().removeprefix('0x')
        r6, c6 = step('returned')
        self.check('a new connection hands the character back at once (before the client subscribes)', not r6['ai'] and hexid(c6['controller']) == hexid(back['identity']) and not c6['ai'] and me in mine,
                   'presence.json', f"my_characters {mine}")
        refused = [self.probe('presence-player', ['SELECT * FROM presence'], token), self.probe('presence-anonymous', ['SELECT * FROM presence'])]
        self.check('presence is private (not to the player, not to anonymous clients)', all(v['status'] == 'rejected' for v in refused), 'presence-player.json')

    def save(self):
        write(self.directory / 'results.json', self.results)
        lines = ['| Check | Result | Evidence | Detail |', '| --- | --- | --- | --- |']
        lines.extend(f'| {r["check"]} | {r["status"]} | {r["evidence"]} | {r["detail"]} |' for r in self.results)
        (self.directory / 'results.md').write_text('\n'.join(lines) + '\n')
        lines = ['| Identity | Reducer | HTTP | Response | Result |', '| --- | --- | --- | --- | --- |']
        lines.extend(f'| {r["identity"]} | {r["reducer"]} | {r["http_status"]} | {r["body"].strip()} | {"PASS" if r["pass"] else "FAIL"} |' for r in self.matrix)
        (self.directory / 'reducers.md').write_text('\n'.join(lines) + '\n')
        for path in self.directory.glob('*'):
            if path.is_file():
                data = path.read_bytes()
                if any(secret and secret.encode() in data for secret in self.secrets):
                    raise RuntimeError(f'credential leaked into {path.name}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--run', required=True)
    parser.add_argument('--query', help='stream a single SQL subscription instead of the fixed suite')
    parser.add_argument('--as-player', action='store_true', help='use the harness player for --query')
    parser.add_argument('--as-admin', action='store_true', help='use the database owner for --query (private tables)')
    parser.add_argument('--seconds', type=int, default=10, help='live query duration, 0 to 300 seconds')
    parser.add_argument('--save', help='fresh evidence basename for --query, without an extension')
    args = parser.parse_args()
    # The shared server on :3300, or a worker's own on another loopback port (LIVING_STDB_URL).
    if not re.fullmatch(r'http://127\.0\.0\.1:\d+', V.URL):
        parser.error('this driver and drop proxy require a local server at http://127.0.0.1:<port>')
    run = Run(args.run)
    if args.query is not None:
        if not 0 <= args.seconds <= 300:
            parser.error('--seconds must be between 0 and 300')
        name = args.save or f'query-{time.time_ns()}'
        if not re.fullmatch(r'[a-zA-Z0-9-]+', name):
            parser.error('--save must contain only letters, digits or hyphens')
        print(f'evidence: {run.directory / (name + ".jsonl")}', file=sys.stderr, flush=True)
        try:
            run.query(args.query, args.as_player, args.seconds, name, args.as_admin)
        except (ValueError, RuntimeError, OSError, subprocess.SubprocessError) as error:
            print(str(error), file=sys.stderr)
            return 1
        return 0
    if args.as_player or args.as_admin or args.save or args.seconds != 10:
        parser.error('--as-player, --as-admin, --save and --seconds require --query')
    try:
        run.run()
    except Exception as error:
        run.save()
        print(str(error), file=sys.stderr)
        return 1
    return int(any(r['status'] in {'FAIL', 'XPASS'} for r in run.results))


if __name__ == '__main__':
    sys.exit(main())
