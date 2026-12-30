"""Offline articulated bodies, breakable attachments and loose loads in a common world."""

from xml.etree import ElementTree as xml

import numpy as np
import mujoco as mj
from scipy.spatial.transform import Rotation

RATE = 240


def node(parent, tag, **attrs):
    def value(x):
        if isinstance(x, (tuple, list, np.ndarray)):
            return " ".join(map(str, x))
        return str(x)

    return xml.SubElement(parent, tag, {k: value(v) for k, v in attrs.items()})


def quat(r):
    return Rotation.from_matrix(r).as_quat(scalar_first=True)


def rotate(axis, angle):
    return Rotation.from_euler(axis, angle, degrees=True).as_matrix()


class World:
    def __init__(self, mu):
        self.model = xml.Element("mujoco")
        node(self.model, "compiler", angle="degree", boundinertia=0.012)
        node(
            self.model,
            "option",
            timestep=1 / RATE,
            integrator="implicit",
            iterations=20,
            tolerance=1e-8,
            cone="elliptic",
            impratio=6,
        )
        default = node(self.model, "default")
        node(
            default,
            "geom",
            solref=[0.014, 1],
            solimp=[0.94, 0.99, 0.003],
            friction=[mu, 0.003, 0.001],
            condim=4,
            contype=1,
            conaffinity=7,
        )
        node(default, "joint", solreflimit=[0.014, 1], armature=0.004)
        self.world = node(self.model, "worldbody")
        self.eq = node(self.model, "equality")
        self.velocity = {}
        self.links = {}
        self.contact = node(self.model, "contact")

    def attach(self, fixed, name):
        """Keep both bodies in the solver while their attachment transmits load."""
        self.links[name] = fixed
        node(self.eq, "weld", name=name, body1=fixed, body2=name, solref=[0.012, 1], solimp=[0.98, 0.999, 0.001])
        node(self.contact, "exclude", body1=fixed, body2=name)

    def articulated(self, root_name, pos, at, rot, v, w, profile):
        """Build a free root and its joint tree. The profile supplies limits, masses and contact shapes."""
        p = {name: rot @ x for name, x in pos.items()}
        root = node(self.world, "body", name=root_name, pos=at)
        node(root, "freejoint")
        self.velocity[root_name] = np.r_[v, w]
        bodies = {root_name: root}

        def part(name, parent, limit, damping, stiffness, axis=None):
            b = bodies[name] = node(bodies[parent], "body", name=name, pos=p[name] - p[parent])
            kw = dict(damping=damping, stiffness=stiffness, limited="true")
            if axis is None:
                node(b, "joint", type="ball", range=[0, limit], **kw)
            else:
                node(b, "joint", type="hinge", axis=rot @ axis, range=limit, **kw)

        def pill(part, a, b, radius, mass):
            node(bodies[part], "geom", type="capsule", fromto=np.r_[a - p[part], b - p[part]], size=radius, mass=mass)

        profile(p, rot, part, pill)
        return p

    def start(self):
        self.m = m = mj.MjModel.from_xml_string(xml.tostring(self.model, encoding="unicode"))
        if m.nhfield:
            m.hfield_data[:] = self.height_samples
        self.d = d = mj.MjData(m)
        for name, vel in self.velocity.items():
            first = m.body(name).dofadr[0]
            d.qvel[first : first + 6] = vel
        self.names = [m.body(i).name for i in range(m.nbody)]
        self.geom = [self.names[m.geom_bodyid[i]] if m.geom_bodyid[i] else m.geom(i).name for i in range(m.ngeom)]
        mj.mj_forward(m, d)

    def release(self, name, brake):
        m, d = self.m, self.d
        d.eq_active[m.equality(name).id] = 0
        m.geom_friction[m.geom_bodyid == m.body(name).id, 0] = brake

    def run(self, duration, trigger=None):
        """Record every substep, including rigid transforms for the continuity check."""
        self.start()
        self.frames = []
        self.hits = {}
        self.events = {}
        self.loads = {}
        m, d = self.m, self.d
        for step in range(round(duration * RATE) + 1):
            self.frames.append((d.xpos.copy(), d.xmat.copy().reshape(-1, 3, 3)))
            if trigger is not None:
                trigger(self, step / RATE)
            mj.mj_step(m, d)
        self.full_xyz, self.full_turn = map(np.stack, zip(*self.frames))
        self.xyz = self.full_xyz[:: RATE // 30]
        self.turn = self.full_turn[:: RATE // 30]

    def point(self, key):
        return self.xyz[:, self.names.index(key)]


def push_load(world, bodies, push, fps, *, axis, friction, damping):
    """Apply a bounded force along a slide joint and allow cargo to move freely."""
    if fps <= 0 or RATE % fps:
        raise ValueError("frame rate must divide the simulation rate")
    cart, *cargo = bodies
    rot = rotate("z", -cart["yaw"])
    body = node(world.world, "body", name="cart", pos=cart["at"], quat=quat(rot))
    node(body, "joint", type="slide", axis=axis, frictionloss=friction, damping=damping)
    boxes = cart["solid"]
    volume = sum(np.prod(box["size"]) for box in boxes)
    for box in boxes:
        node(body, "geom", type="box", pos=box["at"], size=np.array(box["size"]) / 2,
             mass=cart["kg"] * np.prod(box["size"]) / volume)
    for i, load in enumerate(cargo):
        body = node(world.world, "body", name=f"load{i}", pos=load["at"], quat=quat(rotate("z", -load["yaw"])))
        node(body, "freejoint")
        half = np.array(load["size"]) / 2
        node(body, "geom", type="box", size=half, pos=[0, 0, half[2]], mass=load["kg"])
    world.start()
    data, model = world.d, world.m
    drive = model.body("cart").dofadr[0]
    indices = [model.body(name).id for name in ["cart", *(f"load{i}" for i in range(len(cargo)))]]
    positions, turns = [], []
    for step in range(round((push["take"] + 2) * fps) * (RATE // fps) + 1):
        if step % (RATE // fps) == 0:
            mj.mj_forward(model, data)
            positions.append(data.xpos[indices])
            turns.append(data.xmat[indices].reshape(-1, 3, 3))
        # A finite effort at the handle. Heavy loads or sliding cargo alter
        # the distance covered. Let go after braking and allow coasting.
        remaining = push["take"] - step / RATE
        effort = 190 * (push["speed"] * min(1, remaining / 0.35) - data.qvel[drive])
        data.qfrc_applied[drive] = np.clip(effort, -push["force"], push["force"]) if remaining > 0 else 0
        mj.mj_step(model, data)
    if np.max(np.abs(data.qvel[drive:])) > 0.02 or not np.isfinite(positions).all():
        raise ValueError("cart or load still moving after release")
    return np.array(positions), np.array(turns)
