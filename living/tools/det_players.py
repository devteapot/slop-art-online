"""Standard det_compare player workload. No privileged reducer performs a player action."""
import json
import random


GRASS, FOREST, DIRT = 0, 1, 5


def ground(server, db, site, kinds, radius=36, away=()):
    """Find an adjacent pair of the desired tile types, near the fixture but away from its melee."""
    sx, sy = site
    x0, x1 = max(0, int(sx) - radius), int(sx) + radius
    y0, y1 = max(0, int(sy) - radius), int(sy) + radius
    chunks = {}
    for cy in range(y0 // 16, y1 // 16 + 1):
        for cx in range(x0 // 16, x1 // 16 + 1):
            cid = (cy << 16) | cx
            for row in server.sql(db, f"SELECT tiles FROM terrain_chunk WHERE id = {cid}"):
                chunks[cx, cy] = bytes.fromhex(row["tiles"].removeprefix("0x"))

    def tile(x, y):
        data = chunks.get((x // 16, y // 16))
        return data[(y % 16) * 16 + x % 16] if data else None

    sites = sorted(((x + .5 - sx) ** 2 + (y + .5 - sy) ** 2, x, y)
                   for x in range(x0, x1) for y in range(y0, y1)
                   if tile(x, y) in kinds and all((x + .5 - ax)**2 + (y + .5 - ay)**2 > 36
                                                 for ax, ay in away))
    for _, x, y in sites:
        for dx, dy in ((1, 0), (0, 1), (-1, 0), (0, -1)):
            if tile(x + dx, y + dy) in kinds:
                return [x + .5, y + .5], [x + dx + .5, y + dy + .5]
    raise RuntimeError(f"active player fixture needs adjacent terrain {kinds} near {site}")


def timeline(ids, seed, spots):
    """Tick offsets, ordered authenticated calls. Each actor has at most one call per stop."""
    rng = random.Random(seed)
    walk, go, clear, plant, attacker, guard, partner, greeter = ids
    phases = {}

    def add(tick, actor, reducer, *args):
        phases.setdefault(tick, []).append({"actor": actor, "reducer": reducer, "args": args})

    def act(tick, actor, skill, target=None):
        node = {"do": skill}
        if target is not None:
            node["target"] = target
        add(tick, actor, "human_act", json.dumps(node, separators=(",", ":")))

    for i, actor in enumerate(ids):
        add(60, actor, "human_say", f"Fixture {seed}, player {i}.", 0)
    add(90, walk, "human_move", rng.choice([-1.0, 1.0]), 0.0, False)
    act(90, go, "goto", {"at": spots["goto"]})
    act(90, clear, "clear")
    act(90, plant, "plant")
    act(90, partner, "conceive", {"id": greeter})
    act(90, greeter, "wave", {"id": partner})
    add(90, guard, "use_skill", "block", 0, *spots["attack"])
    add(120, attacker, "use_skill", "strike", guard, *spots["guard"])
    add(150, walk, "human_move", 0.0, 0.0, False)
    add(240, guard, "release_skill", "block")
    act(240, greeter, "nod", {"id": partner})
    for group in phases.values():
        rng.shuffle(group)
    return [{"offset": offset, "commands": commands} for offset, commands in sorted(phases.items())]


def stage(server, db, ids, site, seed):
    walk, go, clear, plant, attacker, guard, partner, greeter = ids
    grass, grass_next = ground(server, db, site, (GRASS, DIRT), away=[site])
    trees = server.sql(db, "SELECT x, y FROM resource_node WHERE kind = 'tree'")
    near_tree = min(trees, key=lambda row: ((row["x"] - site[0])**2 + (row["y"] - site[1])**2,
                                          row["x"], row["y"]))
    wood, _ = ground(server, db, (near_tree["x"], near_tree["y"]), (FOREST,), away=[site])
    garden, _ = ground(server, db, site, (GRASS, DIRT), away=[site, grass])
    fight, fight_next = ground(server, db, site, (GRASS, DIRT), away=[site, grass, garden])
    social, social_next = ground(server, db, site, (GRASS, DIRT), away=[site, grass, garden, fight])
    locations = [grass_next, grass, wood, garden, fight, fight_next, social, social_next]
    for actor, location in zip(ids, locations):
        server.call(db, "place_at", [actor, *location])
    server.call(db, "grant_items", [clear, "axe", 1])
    server.call(db, "grant_items", [plant, "berries", 2])
    server.call(db, "grant_know_how", [plant, "planting"])
    server.call(db, "grant_items", [attacker, "spear", 1])
    placed = []
    for actor in ids:
        [row] = server.sql(db, f"SELECT x, y FROM body WHERE id = {actor}")
        placed.append([row["x"], row["y"]])
    spots = {"goto": grass_next, "attack": placed[4], "guard": placed[5]}
    return {"seed": seed, "actors": ids, "locations": placed, "timeline": timeline(ids, seed, spots)}


def drive(servers, db, fixture, t0, ticks, advance, auth, out):
    if ticks <= fixture["timeline"][-1]["offset"]:
        # --stop can deliberately inspect an early divergence. Still play the prefix.
        print(f"det_compare: short stop, replaying only input groups before tick {t0 + ticks}", flush=True)
    tokens = json.loads(auth.read_text())
    with ((out / "player-inputs.jsonl").open("w") as log,
          (out / "player-checkpoints.jsonl").open("w") as checks):
        for group in fixture["timeline"]:
            offset = group["offset"]
            if offset >= ticks:
                break
            tick = t0 + offset
            advance(tick)
            for side, server in zip(("base", "candidate"), servers):
                if offset in (120, 240):
                    actor_filter = " OR ".join(f"id = {actor}" for actor in fixture["actors"])
                    rows = {table: server.sql(db, f"SELECT * FROM {table} WHERE {actor_filter}")
                            for table in ("body", "activity", "vitals")}
                    print(json.dumps({"side": side, "tick": tick, **rows}), file=checks, flush=True)
                for command in group["commands"]:
                    actor = command["actor"]
                    record = {"side": side, "tick": tick, **command}
                    try:
                        server.call(db, command["reducer"], command["args"], token=tokens[str(actor)])
                    except RuntimeError as err:
                        print(json.dumps({**record, "error": str(err)}), file=log, flush=True)
                        raise
                    print(json.dumps({**record, "http": 200}), file=log, flush=True)


def evidence(rows, ids):
    """Retain the actual actor rows, in addition to the comparator's aggregate hashes."""
    def selected(table, key):
        return [r for r in rows[table] if r[key] in ids]

    return {table: selected(table, key) for table, key in (
        ("body", "id"), ("activity", "id"), ("act_outcome", "observer"),
        ("vitals", "id"), ("inventory", "owner"), ("skill_use", "actor"),
        ("bond_offer", "from"), ("experience", "observer"), ("line_seen", "observer"),
    )}
