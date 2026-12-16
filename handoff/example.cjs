'use strict';
const fs = require('fs');
const path = require('path');
const {digest} = require('./handoff.cjs');
const now = Date.now();
const header = {schema:4,project:'demo',revision:2,asOf:new Date(now).toISOString(),expiresAt:new Date(now+3600000).toISOString()};
const tasks = [
  {id:'verify',title:'Check sample output',scopes:[],delivered:true},
  {id:'repair',title:'Fix fixture',scopes:['src'],failed:true,owner:'team-a'},
  {id:'paused',title:'Paused branch',scopes:['docs'],stopped:true}
];
const base = {title:'Check sample output',status:'assigned'};
const cards = [{key:'demo/verify',task_id:'sample-card',revision:1,updated_at:header.asOf,...base,baseHash:digest(base)}];
const dir = fs.mkdtempSync(path.resolve('demo-'));
fs.writeFileSync(path.join(dir,'tasks.json'),JSON.stringify({...header,tasks},null,2));
fs.writeFileSync(path.join(dir,'cards.json'),JSON.stringify({...header,complete:true,lastRevision:1,cards},null,2));
console.log(dir);
