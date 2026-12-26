#!/bin/sh
# What the .rpm needs, for `cargo generate-rpm --auto-req`: rpm's own search over every file but
# PhoeCord's library for an Android phone. That one is linked against Android's libc.so, libm.so and
# libdl.so, which no Linux has: with them in the list dnf refuses the package.
# The file names come on stdin, one a line; the names of what they need go to stdout.
sed '/libpcl\.so$/d' | /usr/lib/rpm/find-requires
