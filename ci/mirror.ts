import { pipeline } from "https://code.netzhansa.com/pipeline.ts";

// Keeps github.com/hanshuebner/scsi-spork the same as this repository: all
// branches and tags, also those that a push without pipelines brought, once a day.
pipeline({ on: { push: ["*"], tags: ["*"], schedule: ["50 4 * * *"] }, cancelOlder: true }, (p) => {
  p.step("mirror", { secrets: ["MIRROR_TOKEN"], exclusive: "mirror", timeout: 20 }, async ({ $, secrets }) => {
    const env = { GIT_TERMINAL_PROMPT: "0", GIT_CONFIG_COUNT: "1", GIT_CONFIG_KEY_0: "http.https://github.com/.extraHeader", GIT_CONFIG_VALUE_0: `Authorization: Basic ${btoa("x-access-token:" + secrets.MIRROR_TOKEN)}` };
    await $`git push --prune https://github.com/hanshuebner/scsi-spork.git +refs/remotes/origin/*:refs/heads/* +refs/tags/*:refs/tags/*`.env(env);
  });
});
