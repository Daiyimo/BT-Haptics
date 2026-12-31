// SPDX-License-Identifier: GPL-3.0-only
// Called only from the ordinary explicit start click, not from a device poll.
export async function prepareReceiverProcess(selection,current,send) {
  if (!current() || !/^[0-9a-f]{64}$/i.test(selection.bindingRevision)) return null;
  const grant=await send("prepare",selection);
  if (!/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i.test(grant?.confirmation)
    || grant.maxSeconds!==900 || grant.maxLevel!==26 || grant.expiresInSeconds!==30) return null;
  if (!current()) {
    await send("cancel",{confirmation:grant.confirmation}).catch(()=>{});
    return null;
  }
  return grant.confirmation;
}
