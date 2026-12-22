# Examples

`library/` is the example project that comes with the app: "Example: Look, no hands", a 26-second film about the
editor, made in the editor. The app copies it into your projects the first time it starts. Delete it and it does not
come back.

It is one editable project with no rendered parts: 15 tracks, 16 nested compositions, one camera flying through a 3D
scene, keyframed materials and text, optical flow slow motion and a mixed soundtrack. Open a composition to see how its
part is made.

- The folder is laid out like a workspace: `projects/<id>/` and `media/<id>/`.
- The clips were generated with Google's Gemini Omni 1.2 Flash and the music with Lyria 4. The people in them do not
  exist. The sound effects are synthesized, and the panels are pictures of the app.
- Render it without opening the app, from this folder:
  `video-editor export library/projects/example-look-no-hands/project.json film.mp4 --codec h264`.

`sample-project.json` is a small project for trying the command line.
