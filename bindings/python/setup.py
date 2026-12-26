"""Builds the library with cargo and puts it into the wheel.

The wheel holds two builds on x86-64: one for any processor, and a fast one for
those with AVX2, chosen when the package is imported. BLITZPDF_TARGET builds for
another Rust target.
"""
import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

from setuptools import Distribution, setup
from setuptools.command.bdist_wheel import bdist_wheel
from setuptools.command.build_py import build_py

HERE = Path(__file__).resolve().parent
CRATE = HERE.parent / "ffi"
END = {"win32": ".dll", "darwin": ".dylib"}.get(sys.platform, ".so")


class Build(build_py):
    def run(self):
        super().run()
        out = Path(self.build_lib) / "blitzpdf"
        out.mkdir(parents=True, exist_ok=True)
        target = os.environ.get("BLITZPDF_TARGET", "")
        x86 = (target or platform.machine()).lower().startswith(("x86_64", "amd64"))
        for name, flags in [("_blitzpdf", "")] + ([("_blitzpdf_v3", "-Ctarget-cpu=x86-64-v3")] if x86 else []):
            folder = Path(self.build_temp if hasattr(self, "build_temp") else "build").resolve() / name
            cmd = ["cargo", "build", "--release", "--locked", "--manifest-path", str(CRATE / "Cargo.toml"), "--target-dir", str(folder)]
            subprocess.check_call(cmd + (["--target", target] if target else []), env={**os.environ, "RUSTFLAGS": flags})
            made = folder / target / "release" / (("" if sys.platform == "win32" else "lib") + "blitzpdf_ffi" + END)
            shutil.copy(made, out / (name + END))


class Wheel(bdist_wheel):
    def finalize_options(self):
        super().finalize_options()
        self.root_is_pure = False

    def get_tag(self):  # no C API of Python is used: one wheel for all versions
        return "py3", "none", super().get_tag()[2]


class Dist(Distribution):
    def has_ext_modules(self):
        return True


setup(cmdclass={"build_py": Build, "bdist_wheel": Wheel}, distclass=Dist)
