def _boundary(project, names, pipes, tree, checks, runner_tmp, hits, current):
    # The runner's side of the separation (C7.3/C7.4, pass 3): the project's
    # modules are never imported here. Each one is a proxy the app writes:
    # a call, a public attribute, an iteration... is one JSON message to the
    # project's own process, which runs in a jail of its own. Nothing but
    # JSON comes back; anything else (an introspection, a dunder, a value
    # that is not JSON) is refused, the check failed with the reason.
    import base64
    import builtins
    import errno
    import importlib.abc
    import importlib.machinery
    import io
    import json
    import os
    import sys
    import time
    import types

    class SubrosaBoundary(AttributeError):
        """What the separation does not pass.

        An `AttributeError`, so the interpreter's own tooling that probes a
        name (`hasattr`, `inspect.getmodule`) reads it as absent; a check
        that reads it fails on it, with its reason, and the test is judged
        by that failure (`TestStatus::Boundary`). Caught by the check, it
        told the check nothing: stubs and real code are refused alike."""

    class SubrosaIntrospection(Exception):
        """The same refusal for the names only an introspection reads
        (`inspect.signature` reads `__signature__` and swallows an
        `AttributeError`): it propagates, so the check is asked about."""

    SubrosaIntrospection.__name__ = SubrosaIntrospection.__qualname__ = "SubrosaBoundary"

    def refuse(why):
        raise SubrosaBoundary("Sub Rosa separates the project from the checks: " + why)

    # Read by an introspection alone, never by the interpreter's tooling
    # probing a name: a closed list.
    introspection = frozenset((
        "__signature__", "__text_signature__", "__code__", "__defaults__",
        "__kwdefaults__", "__globals__", "__closure__", "__annotations__",
        "__func__", "__self__",
    ))

    # The pipes: the request side opened without blocking until the
    # project's process is there to read it (bounded), then the reply side.
    request_path, reply_path = pipes
    deadline = time.monotonic() + 20
    while True:
        try:
            write_fd = os.open(request_path, os.O_WRONLY | os.O_NONBLOCK)
            break
        except OSError as error:
            if error.errno != errno.ENXIO or time.monotonic() > deadline:
                raise
            time.sleep(0.02)
    os.set_blocking(write_fd, True)
    os.set_inheritable(write_fd, False)
    read_fd = os.open(reply_path, os.O_RDONLY)
    os.set_inheritable(read_fd, False)
    inbox = io.BufferedReader(io.FileIO(read_fd, "r", closefd=True))
    initial_env = dict(os.environ)
    initial_cwd = os.getcwd()
    exceptions = {}
    # The bases a class of the project's errors may have: data errors, a
    # closed list. Never `AssertionError`, `KeyboardInterrupt`,
    # `SystemExit`, `GeneratorExit`, `StopIteration` or pytest's outcomes.
    data_errors = {name: getattr(builtins, name) for name in (
        "ArithmeticError", "AttributeError", "BufferError", "EOFError", "FileExistsError",
        "FileNotFoundError", "FloatingPointError", "ImportError", "IndexError", "IsADirectoryError",
        "KeyError", "LookupError", "ModuleNotFoundError", "NameError", "NotADirectoryError",
        "NotImplementedError", "OSError", "OverflowError", "PermissionError", "RecursionError",
        "RuntimeError", "TimeoutError", "TypeError", "UnboundLocalError", "UnicodeDecodeError",
        "UnicodeEncodeError", "UnicodeError", "ValueError", "ZeroDivisionError",
    )}

    def ask(message):
        if os.getcwd() != initial_cwd:
            refuse("the check changed the current folder the project would run in")
        changed = {key: value for key, value in os.environ.items() if initial_env.get(key) != value}
        if changed or any(key not in os.environ for key in initial_env):
            message["env"] = changed
            message["unset"] = [key for key in initial_env if key not in os.environ]
        body = (json.dumps(message, separators=(",", ":")) + "\n").encode("utf-8")
        while body:
            body = body[os.write(write_fd, body):]
        line = inbox.readline()
        if not line:
            refuse("the project's process ended")
        reply = json.loads(line)
        if "refused" in reply:
            refuse(str(reply["refused"]))
        if reply.get("out"):
            sys.stdout.write(reply["out"])
        if reply.get("err"):
            sys.stderr.write(reply["err"])
        if "raise" in reply:
            raise exception_of(reply["raise"])
        return decode(reply["ok"])

    def exception_class(description):
        # Always a class made here (pass 4, D5), never one of the runner's
        # own: the project names it, and the project is not trusted with
        # what the runner's own classes mean (an assertion, an interrupt,
        # an exit, a skip). Its base is the first of its bases in a closed
        # list of data errors, so `pytest.raises(ValueError)` holds; else
        # `Exception`.
        name = str(description.get("name", "Exception"))
        if not name.isidentifier():
            name = "ProjectError"
        key = (str(description.get("id", name)), name)
        made = exceptions.get(key)
        if made is None:
            base = Exception
            for candidate in description.get("bases", []):
                found = data_errors.get(candidate) if isinstance(candidate, str) else None
                if found is not None:
                    base = found
                    break
            made = type(name, (base,), {"__module__": "subrosa.project"})
            exceptions[key] = made
        return made

    def exception_of(description):
        cls = exception_class(description)
        args = [decode(arg) for arg in description.get("args", [])]
        try:
            return cls(*args)
        except Exception:
            pass
        try:
            return cls(str(description.get("text", "")))
        except Exception:
            made = cls.__new__(cls)
            made.args = (str(description.get("text", "")),)
            return made

    def plain(value):
        # A value the check may pass: JSON, tuples, sets, bytes, a handle.
        kind = type(value)
        if value is None or kind in (bool, int, str):
            if kind is str and runner_tmp and (value == runner_tmp or value.startswith(runner_tmp.rstrip("/") + "/")):
                refuse("the check passes the project a path of its own temporary folder: the project writes only its own")
            return value
        if kind is float:
            if value != value or value in (float("inf"), float("-inf")):
                return {"$float": repr(value)}
            return value
        if kind is list:
            return [plain(item) for item in value]
        if kind is tuple:
            return {"$tuple": [plain(item) for item in value]}
        if kind is dict:
            return {"$dict": [[plain(key), plain(item)] for key, item in value.items()]}
        if kind is set:
            return {"$set": [plain(item) for item in value]}
        if kind is frozenset:
            return {"$frozenset": [plain(item) for item in value]}
        if kind is bytes:
            return {"$bytes": base64.b64encode(value).decode("ascii")}
        if kind is Remote:
            return {"$handle": object.__getattribute__(value, "_h")}
        refuse("the check passes the project a %s, which is not JSON" % kind.__name__)

    def decode(value):
        if isinstance(value, list):
            return [decode(item) for item in value]
        if isinstance(value, dict):
            if "$handle" in value:
                if value.get("kind") == "exception":
                    return exception_class(value)
                return Remote(value["$handle"], value.get("kind", "object"))
            if "$tuple" in value:
                return tuple(decode(item) for item in value["$tuple"])
            if "$dict" in value:
                return {decode(key): decode(item) for key, item in value["$dict"]}
            if "$set" in value:
                return set(decode(item) for item in value["$set"])
            if "$frozenset" in value:
                return frozenset(decode(item) for item in value["$frozenset"])
            if "$bytes" in value:
                return base64.b64decode(value["$bytes"])
            if "$float" in value:
                return float(value["$float"])
            refuse("the project answered a value the boundary does not read")
        return value

    # Read on a proxy without a message: harmless and needed by the
    # tooling (pytest's explanations, `isinstance`). A closed list.
    tooling = frozenset(("__class__",))

    class Remote:
        """A value of the project's process, by its handle."""

        __slots__ = ("_h", "_kind")

        def __init__(self, handle, kind):
            object.__setattr__(self, "_h", handle)
            object.__setattr__(self, "_kind", kind)

        def __getattribute__(self, name):
            if name in tooling:
                return object.__getattribute__(self, name)
            if name in introspection:
                raise SubrosaIntrospection("Sub Rosa separates the project from the checks: the check reads %s of the project's code" % name)
            if name.startswith("_"):
                refuse("the check reads %s of the project's code" % name)
            return ask({"op": "attr", "h": object.__getattribute__(self, "_h"), "name": name})

        def __setattr__(self, name, value):
            refuse("the check writes %s into the project's code" % name)

        def __delattr__(self, name):
            refuse("the check removes %s from the project's code" % name)

        def __call__(self, *args, **kwargs):
            return ask({"op": "call", "h": object.__getattribute__(self, "_h"), "args": [plain(arg) for arg in args], "kwargs": {str(key): plain(item) for key, item in kwargs.items()}})

        def __iter__(self):
            return builtins.iter(ask({"op": "iter", "h": object.__getattribute__(self, "_h")}))

        def __len__(self):
            return ask({"op": "len", "h": object.__getattribute__(self, "_h")})

        def __bool__(self):
            if object.__getattribute__(self, "_kind") == "callable":
                return True
            return ask({"op": "bool", "h": object.__getattribute__(self, "_h")})

        def __getitem__(self, key):
            return ask({"op": "getitem", "h": object.__getattribute__(self, "_h"), "key": plain(key)})

        def __contains__(self, item):
            return ask({"op": "contains", "h": object.__getattribute__(self, "_h"), "item": plain(item)})

        def __str__(self):
            return ask({"op": "str", "h": object.__getattribute__(self, "_h")})

        def __repr__(self):
            return "<a value of the project's code>"

        def __eq__(self, other):
            # Equality of values only: a handle is equal to itself, never
            # to what the project's own `__eq__` would say.
            return type(other) is Remote and object.__getattribute__(other, "_h") == object.__getattribute__(self, "_h")

        def __ne__(self, other):
            return not self.__eq__(other)

        def __hash__(self):
            return hash(("subrosa", object.__getattribute__(self, "_h")))

    # What the import system sets and reads on a module: a closed list.
    machinery = frozenset(("__name__", "__spec__", "__loader__", "__path__", "__package__", "__class__"))

    class ProxyModule(types.ModuleType):
        def __getattribute__(self, name):
            if name in machinery:
                return types.ModuleType.__getattribute__(self, name)
            if name == "__all__":
                return sorted(names)
            cache = types.ModuleType.__getattribute__(self, "__dict__")
            if name in cache and not name.startswith("_"):
                return cache[name]
            if name.startswith("_"):
                refuse("the check reads %s of the project's module" % name)
            if name not in names:
                refuse("the check reads %s, which the card does not name" % name)
            if name not in cache:
                cache[name] = ask({"op": "attr", "module": types.ModuleType.__getattribute__(self, "__name__"), "name": name})
            return cache[name]

        def __setattr__(self, name, value):
            if type(value) is ProxyModule and "." not in name:
                # A submodule the import system binds on its package.
                types.ModuleType.__setattr__(self, name, value)
                return
            if name in machinery or name in ("__file__", "__cached__"):
                if name in ("__file__", "__cached__"):
                    return
                types.ModuleType.__setattr__(self, name, value)
                return
            refuse("the check writes %s into the project's module" % name)

        def __delattr__(self, name):
            refuse("the check removes %s from the project's module" % name)

        def __dir__(self):
            return sorted(names)

        def __repr__(self):
            return "<a module of the project's code>"

    class Loader(importlib.abc.Loader):
        def create_module(self, spec):
            return ProxyModule(spec.name)

        def exec_module(self, module):
            package = ask({"op": "import", "module": module.__name__})
            if package:
                module.__path__ = []

    loader = Loader()
    stdlib_names = frozenset(sys.stdlib_module_names)

    class Finder:
        def find_spec(self, name, path=None, target=None):
            root = name.split(".")[0]
            if root not in project or root in stdlib_names:
                return None
            if "." in name and path is None:
                return None
            spec = importlib.machinery.ModuleSpec(name, loader, origin="subrosa-proxy", is_package=True)
            spec.has_location = False
            return spec

    sys.meta_path.insert(0, Finder())

    # Reading the project's files from a check: refused (its code is the
    # project's process's alone), the checks' own files excepted.
    tree_root = tree.rstrip("/") + "/"
    own = frozenset(tree_root + check for check in checks)

    def audit(event, args):
        if event == "open" and args:
            path = args[0]
            if isinstance(path, bytes):
                path = path.decode("utf-8", "replace")
            if isinstance(path, str):
                absolute = os.path.normpath(os.path.join(initial_cwd, path))
                if absolute.startswith(tree_root) and absolute not in own:
                    refuse("the check reads a file of the project: %s" % path)

    sys.addaudithook(audit)
    return SubrosaBoundary
