def _serve():
    import base64
    import builtins
    import importlib
    import io
    import json
    import math
    import os
    import sys
    import sysconfig

    tree = __TREE__
    folder = __FOLDER__
    venv = __VENV__
    names = frozenset(__NAMES__)
    request_path, reply_path = __PIPES__

    std = [sysconfig.get_paths()[key] for key in ("stdlib", "platstdlib")]
    under = lambda path, root: path == root or path.startswith(root.rstrip("/") + "/")
    stdlib = lambda path: "site-packages" not in path and any(under(path, root) for root in std)
    lent = [p for p in sys.path if venv and p and "site-packages" in p and (under(p, venv) or not under(p, folder))]
    sys.path[:] = [tree, tree + "/src"] + [p for p in sys.path if p and stdlib(p)] + lent
    sys.meta_path[:] = [f for f in sys.meta_path if type(f).__module__ in ("_frozen_importlib", "_frozen_importlib_external") or getattr(f, "__module__", "") in ("_frozen_importlib", "_frozen_importlib_external")]
    os.chdir(tree)
    initial_env = dict(os.environ)

    inbox = io.BufferedReader(io.FileIO(request_path, "r"))
    outbox = io.FileIO(reply_path, "w")

    objects = {}
    counter = [0]
    modules = {}

    def keep(value):
        counter[0] += 1
        objects[counter[0]] = value
        return counter[0]

    def builtin_bases(cls):
        return [c.__name__ for c in cls.__mro__ if getattr(builtins, c.__name__, None) is c]

    def describe(value):
        handle = {"$handle": keep(value)}
        if isinstance(value, type) and issubclass(value, BaseException):
            handle["kind"] = "exception"
            handle["name"] = value.__name__
            handle["id"] = "%s.%s" % (getattr(value, "__module__", ""), getattr(value, "__qualname__", value.__name__))
            handle["bases"] = builtin_bases(value)
        else:
            handle["kind"] = "callable" if callable(value) else "object"
        return handle

    def enc(value, depth=0):
        if depth > 64:
            raise ValueError("a value nested too deep to pass")
        if value is None or value is True or value is False:
            return value
        if isinstance(value, bool):
            return bool(value)
        if isinstance(value, int):
            return int.__add__(value, 0)
        if isinstance(value, float):
            number = float.__add__(value, 0.0)
            if math.isnan(number) or math.isinf(number):
                return {"$float": repr(number)}
            return number
        if isinstance(value, str):
            return str.__add__(value, "")
        if isinstance(value, (bytes, bytearray)):
            return {"$bytes": base64.b64encode(bytes(value)).decode("ascii")}
        if isinstance(value, tuple):
            return {"$tuple": [enc(item, depth + 1) for item in tuple.__iter__(value)]}
        if isinstance(value, list):
            return [enc(item, depth + 1) for item in list.__iter__(value)]
        if isinstance(value, dict):
            return {"$dict": [[enc(key, depth + 1), enc(item, depth + 1)] for key, item in dict.items(value)]}
        if isinstance(value, frozenset):
            return {"$frozenset": [enc(item, depth + 1) for item in frozenset.__iter__(value)]}
        if isinstance(value, set):
            return {"$set": [enc(item, depth + 1) for item in set.__iter__(value)]}
        return describe(value)

    def dec(value):
        if isinstance(value, list):
            return [dec(item) for item in value]
        if isinstance(value, dict):
            if "$handle" in value:
                return objects[value["$handle"]]
            if "$tuple" in value:
                return tuple(dec(item) for item in value["$tuple"])
            if "$dict" in value:
                return {dec(key): dec(item) for key, item in value["$dict"]}
            if "$set" in value:
                return set(dec(item) for item in value["$set"])
            if "$frozenset" in value:
                return frozenset(dec(item) for item in value["$frozenset"])
            if "$bytes" in value:
                return base64.b64decode(value["$bytes"])
            if "$float" in value:
                return float(value["$float"])
            raise ValueError("an unknown value")
        return value

    def public(name):
        return isinstance(name, str) and name[:1].isalpha() and name.replace("_", "a").isalnum()

    def raised(error):
        cls = type(error)
        try:
            args = [enc(arg) for arg in error.args]
        except BaseException:
            args = [str(error)]
        return {"raise": {"name": cls.__name__, "id": "%s.%s" % (getattr(cls, "__module__", ""), getattr(cls, "__qualname__", cls.__name__)), "bases": builtin_bases(cls), "args": args, "text": str(error)[:2000]}}

    def captured(action):
        out, err = io.StringIO(), io.StringIO()
        old = sys.stdout, sys.stderr
        sys.stdout, sys.stderr = out, err
        try:
            reply = {"ok": enc(action())}
        except BaseException as error:
            reply = raised(error)
        finally:
            sys.stdout, sys.stderr = old
        reply["out"] = out.getvalue()[:65536]
        reply["err"] = err.getvalue()[:65536]
        return reply

    def environment(message):
        wanted = dict(initial_env)
        for key, value in message.get("env", {}).items():
            wanted[key] = value
        for key in message.get("unset", []):
            wanted.pop(key, None)
        for key in list(os.environ):
            if key not in wanted:
                del os.environ[key]
        for key, value in wanted.items():
            if os.environ.get(key) != value:
                os.environ[key] = value

    def handle(message):
        op = message.get("op")
        if op == "import":
            module = message["module"]
            def load():
                found = importlib.import_module(module)
                modules[module] = found
                return hasattr(found, "__path__")
            return captured(load)
        if op == "attr":
            name = message["name"]
            if "module" in message:
                if name not in names:
                    return {"refused": "the card does not name %s" % name}
                module = modules.get(message["module"])
                if module is None:
                    return {"refused": "a module that was not imported"}
                return captured(lambda: getattr(module, name))
            if not public(name):
                return {"refused": "a name that is not public: %s" % name}
            target = objects[message["h"]]
            return captured(lambda: getattr(target, name))
        target = objects.get(message.get("h"))
        if target is None:
            return {"refused": "an unknown handle"}
        environment(message)
        if op == "call":
            args = [dec(arg) for arg in message.get("args", [])]
            kwargs = {key: dec(item) for key, item in message.get("kwargs", {}).items()}
            return captured(lambda: target(*args, **kwargs))
        if op == "iter":
            def items():
                out = []
                for item in target:
                    out.append(item)
                    if len(out) > 100000:
                        raise ValueError("an iteration too long to pass")
                return out
            return captured(items)
        if op == "len":
            return captured(lambda: len(target))
        if op == "bool":
            return captured(lambda: bool(target))
        if op == "str":
            return captured(lambda: str(target))
        if op == "getitem":
            key = dec(message["key"])
            return captured(lambda: target[key])
        if op == "contains":
            item = dec(message["item"])
            return captured(lambda: item in target)
        return {"refused": "an operation the boundary does not pass"}

    while True:
        line = inbox.readline()
        if not line:
            return 0
        try:
            message = json.loads(line)
            reply = handle(message)
        except BaseException as error:
            reply = {"refused": "the project could not answer: %s" % type(error).__name__}
        body = (json.dumps(reply, separators=(",", ":")) + "\n").encode("utf-8")
        while body:
            body = body[outbox.write(body):]


raise SystemExit(_serve())
