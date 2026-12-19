# Third-party notices for the engine host

The engine host depends on one proprietary SDK. It is used as published, unmodified, as a dependency; none of its code is
copied into this repository. Its licence file is reproduced here as it ships in the package; the app bundle carries this file in
`Contents/Resources/sdk` beside the SDK (docs/sdk-default-plan.md, step 4). The permissions Orbyn Engineering relies on are not reproduced here.

## @cursor/sdk 1.5.5

Licence field: "SEE LICENSE IN LICENSE.md". `LICENSE.md` of the package:

> # Cursor SDK License
>
> © Anysphere Inc. All rights reserved. Use is subject to Cursor's [Terms of Service](https://cursor.com/terms-of-service).

Its dependencies are `@bufbuild/protobuf` 1.10.0 (Apache-2.0 AND BSD-3-Clause), `@statsig/js-client` 3.31.0, `@connectrpc/connect` and
`@connectrpc/connect-web` (Apache-2.0), plus the platform packages `@cursor/sdk-<platform>` it ships native code in.

## Other npm dependencies

The remaining packages in `package-lock.json` are MIT, ISC, Apache-2.0, BSD-2-Clause, BSD-3-Clause or Unlicense, and keep their
own licence files in their packages. The bundle step does not generate an aggregate notice today: it copies this file and the staged packages, whose own licence files ship with them.
