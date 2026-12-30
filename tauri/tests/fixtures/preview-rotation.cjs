'use strict';
// Only public test vectors leave this process. No private key is serialized.
const {installer,signingFixture}=require('./publish-signing.cjs');
const {manifest}=require('../../preview-release.cjs');
const config=require('../../src-tauri/tauri.preview.conf.json');

function vectors() {
  const old=signingFixture(),fresh=signingFixture();
  const bridge='2.0.0-preview.15', next='2.0.0-preview.16';
  const pub=pair=>Buffer.from('untrusted comment: minisign public key\n'+pair.publicKey+'\n').toString('base64');
  function make(pair,version,signedVersion,body) {
    const bundle=pair.signedBundle(version,body,signedVersion);
    const signature=bundle.get(installer+'.sig').toString();
    return {body,signature,document:manifest({...config,version},signature)};
  }
  return {
    oldKey:pub(old),newKey:pub(fresh),bridge,next,
    candidate:make(fresh,config.version,config.version,'synthetic release candidate'),
    manual:make(fresh,bridge,bridge,'synthetic manual payload'),
    upgrade:make(fresh,next,next,'synthetic upgrade payload'),
    other:make(old,next,next,'synthetic upgrade payload'),
    mismatch:make(fresh,next,bridge,'synthetic upgrade payload'),
    unbound:make(fresh,next,undefined,'synthetic upgrade payload')
  };
}
if(require.main===module) {
  try { process.stdout.write(JSON.stringify(vectors())); }
  catch(error) { console.error(error.stack); process.exitCode=1; }
}
module.exports={vectors};
