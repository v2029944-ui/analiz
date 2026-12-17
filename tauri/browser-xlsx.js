/* Автономное чтение XLSX: ZIP/DEFLATE + XML. Не требует сетевых запросов. */
(function () {
  'use strict';

  /*
MIT License

Copyright (c) 2015-present Devon Govett

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
  */

var TINF_OK = 0;
var TINF_DATA_ERROR = -3;

function Tree() {
  this.table = new Uint16Array(16);   /* table of code length counts */
  this.trans = new Uint16Array(288);  /* code -> symbol translation table */
}

function Data(source, dest) {
  this.source = source;
  this.sourceIndex = 0;
  this.tag = 0;
  this.bitcount = 0;

  this.dest = dest;
  this.destLen = 0;

  this.ltree = new Tree();  /* dynamic length/symbol tree */
  this.dtree = new Tree();  /* dynamic distance tree */
}

/* --------------------------------------------------- *
 * -- uninitialized global data (static structures) -- *
 * --------------------------------------------------- */

var sltree = new Tree();
var sdtree = new Tree();

/* extra bits and base tables for length codes */
var length_bits = new Uint8Array(30);
var length_base = new Uint16Array(30);

/* extra bits and base tables for distance codes */
var dist_bits = new Uint8Array(30);
var dist_base = new Uint16Array(30);

/* special ordering of code length codes */
var clcidx = new Uint8Array([
  16, 17, 18, 0, 8, 7, 9, 6,
  10, 5, 11, 4, 12, 3, 13, 2,
  14, 1, 15
]);

/* used by tinf_decode_trees, avoids allocations every call */
var code_tree = new Tree();
var lengths = new Uint8Array(288 + 32);

/* ----------------------- *
 * -- utility functions -- *
 * ----------------------- */

/* build extra bits and base tables */
function tinf_build_bits_base(bits, base, delta, first) {
  var i, sum;

  /* build bits table */
  for (i = 0; i < delta; ++i) bits[i] = 0;
  for (i = 0; i < 30 - delta; ++i) bits[i + delta] = i / delta | 0;

  /* build base table */
  for (sum = first, i = 0; i < 30; ++i) {
    base[i] = sum;
    sum += 1 << bits[i];
  }
}

/* build the fixed huffman trees */
function tinf_build_fixed_trees(lt, dt) {
  var i;

  /* build fixed length tree */
  for (i = 0; i < 7; ++i) lt.table[i] = 0;

  lt.table[7] = 24;
  lt.table[8] = 152;
  lt.table[9] = 112;

  for (i = 0; i < 24; ++i) lt.trans[i] = 256 + i;
  for (i = 0; i < 144; ++i) lt.trans[24 + i] = i;
  for (i = 0; i < 8; ++i) lt.trans[24 + 144 + i] = 280 + i;
  for (i = 0; i < 112; ++i) lt.trans[24 + 144 + 8 + i] = 144 + i;

  /* build fixed distance tree */
  for (i = 0; i < 5; ++i) dt.table[i] = 0;

  dt.table[5] = 32;

  for (i = 0; i < 32; ++i) dt.trans[i] = i;
}

/* given an array of code lengths, build a tree */
var offs = new Uint16Array(16);

function tinf_build_tree(t, lengths, off, num) {
  var i, sum;

  /* clear code length count table */
  for (i = 0; i < 16; ++i) t.table[i] = 0;

  /* scan symbol lengths, and sum code length counts */
  for (i = 0; i < num; ++i) t.table[lengths[off + i]]++;

  t.table[0] = 0;

  /* compute offset table for distribution sort */
  for (sum = 0, i = 0; i < 16; ++i) {
    offs[i] = sum;
    sum += t.table[i];
  }

  /* create code->symbol translation table (symbols sorted by code) */
  for (i = 0; i < num; ++i) {
    if (lengths[off + i]) t.trans[offs[lengths[off + i]]++] = i;
  }
}

/* ---------------------- *
 * -- decode functions -- *
 * ---------------------- */

/* get one bit from source stream */
function tinf_getbit(d) {
  /* check if tag is empty */
  if (!d.bitcount--) {
    /* load next tag */
    d.tag = d.source[d.sourceIndex++];
    d.bitcount = 7;
  }

  /* shift bit out of tag */
  var bit = d.tag & 1;
  d.tag >>>= 1;

  return bit;
}

/* read a num bit value from a stream and add base */
function tinf_read_bits(d, num, base) {
  if (!num)
    return base;

  while (d.bitcount < 24) {
    d.tag |= d.source[d.sourceIndex++] << d.bitcount;
    d.bitcount += 8;
  }

  var val = d.tag & (0xffff >>> (16 - num));
  d.tag >>>= num;
  d.bitcount -= num;
  return val + base;
}

/* given a data stream and a tree, decode a symbol */
function tinf_decode_symbol(d, t) {
  while (d.bitcount < 24) {
    d.tag |= d.source[d.sourceIndex++] << d.bitcount;
    d.bitcount += 8;
  }

  var sum = 0, cur = 0, len = 0;
  var tag = d.tag;

  /* get more bits while code value is above sum */
  do {
    cur = 2 * cur + (tag & 1);
    tag >>>= 1;
    ++len;

    sum += t.table[len];
    cur -= t.table[len];
  } while (cur >= 0);

  d.tag = tag;
  d.bitcount -= len;

  return t.trans[sum + cur];
}

/* given a data stream, decode dynamic trees from it */
function tinf_decode_trees(d, lt, dt) {
  var hlit, hdist, hclen;
  var i, num, length;

  /* get 5 bits HLIT (257-286) */
  hlit = tinf_read_bits(d, 5, 257);

  /* get 5 bits HDIST (1-32) */
  hdist = tinf_read_bits(d, 5, 1);

  /* get 4 bits HCLEN (4-19) */
  hclen = tinf_read_bits(d, 4, 4);

  for (i = 0; i < 19; ++i) lengths[i] = 0;

  /* read code lengths for code length alphabet */
  for (i = 0; i < hclen; ++i) {
    /* get 3 bits code length (0-7) */
    var clen = tinf_read_bits(d, 3, 0);
    lengths[clcidx[i]] = clen;
  }

  /* build code length tree */
  tinf_build_tree(code_tree, lengths, 0, 19);

  /* decode code lengths for the dynamic trees */
  for (num = 0; num < hlit + hdist;) {
    var sym = tinf_decode_symbol(d, code_tree);

    switch (sym) {
      case 16:
        /* copy previous code length 3-6 times (read 2 bits) */
        var prev = lengths[num - 1];
        for (length = tinf_read_bits(d, 2, 3); length; --length) {
          lengths[num++] = prev;
        }
        break;
      case 17:
        /* repeat code length 0 for 3-10 times (read 3 bits) */
        for (length = tinf_read_bits(d, 3, 3); length; --length) {
          lengths[num++] = 0;
        }
        break;
      case 18:
        /* repeat code length 0 for 11-138 times (read 7 bits) */
        for (length = tinf_read_bits(d, 7, 11); length; --length) {
          lengths[num++] = 0;
        }
        break;
      default:
        /* values 0-15 represent the actual code lengths */
        lengths[num++] = sym;
        break;
    }
  }

  /* build dynamic trees */
  tinf_build_tree(lt, lengths, 0, hlit);
  tinf_build_tree(dt, lengths, hlit, hdist);
}

/* ----------------------------- *
 * -- block inflate functions -- *
 * ----------------------------- */

/* given a stream and two trees, inflate a block of data */
function tinf_inflate_block_data(d, lt, dt) {
  while (1) {
    var sym = tinf_decode_symbol(d, lt);

    /* check for end of block */
    if (sym === 256) {
      return TINF_OK;
    }

    if (sym < 256) {
      d.dest[d.destLen++] = sym;
    } else {
      var length, dist, offs;
      var i;

      sym -= 257;

      /* possibly get more bits from length code */
      length = tinf_read_bits(d, length_bits[sym], length_base[sym]);

      dist = tinf_decode_symbol(d, dt);

      /* possibly get more bits from distance code */
      offs = d.destLen - tinf_read_bits(d, dist_bits[dist], dist_base[dist]);

      /* copy match */
      for (i = offs; i < offs + length; ++i) {
        d.dest[d.destLen++] = d.dest[i];
      }
    }
  }
}

/* inflate an uncompressed block of data */
function tinf_inflate_uncompressed_block(d) {
  var length, invlength;
  var i;

  /* unread from bitbuffer */
  while (d.bitcount >= 8) {
    d.sourceIndex--;
    d.bitcount -= 8;
  }

  /* get length */
  length = d.source[d.sourceIndex + 1];
  length = 256 * length + d.source[d.sourceIndex];

  /* get one's complement of length */
  invlength = d.source[d.sourceIndex + 3];
  invlength = 256 * invlength + d.source[d.sourceIndex + 2];

  /* check length */
  if (length !== (~invlength & 0x0000ffff))
    return TINF_DATA_ERROR;

  d.sourceIndex += 4;

  /* copy block */
  for (i = length; i; --i)
    d.dest[d.destLen++] = d.source[d.sourceIndex++];

  /* make sure we start next block on a byte boundary */
  d.bitcount = 0;

  return TINF_OK;
}

/* inflate stream from source to dest */
function tinf_uncompress(source, dest) {
  var d = new Data(source, dest);
  var bfinal, btype, res;

  do {
    /* read final block flag */
    bfinal = tinf_getbit(d);

    /* read block type (2 bits) */
    btype = tinf_read_bits(d, 2, 0);

    /* decompress block */
    switch (btype) {
      case 0:
        /* decompress uncompressed block */
        res = tinf_inflate_uncompressed_block(d);
        break;
      case 1:
        /* decompress block with fixed huffman trees */
        res = tinf_inflate_block_data(d, sltree, sdtree);
        break;
      case 2:
        /* decompress block with dynamic huffman trees */
        tinf_decode_trees(d, d.ltree, d.dtree);
        res = tinf_inflate_block_data(d, d.ltree, d.dtree);
        break;
      default:
        res = TINF_DATA_ERROR;
    }

    if (res !== TINF_OK)
      throw new Error('Data error');

  } while (!bfinal);

  if (d.destLen < d.dest.length) {
    if (typeof d.dest.slice === 'function')
      return d.dest.slice(0, d.destLen);
    else
      return d.dest.subarray(0, d.destLen);
  }

  return d.dest;
}

/* -------------------- *
 * -- initialization -- *
 * -------------------- */

/* build fixed huffman trees */
tinf_build_fixed_trees(sltree, sdtree);

/* build extra bits and base tables */
tinf_build_bits_base(length_bits, length_base, 4, 3);
tinf_build_bits_base(dist_bits, dist_base, 2, 1);

/* fix a special case */
length_bits[28] = 0;
length_base[28] = 258;



  const utf8 = new TextDecoder('utf-8');
  function u16(b,p){return b[p]|b[p+1]<<8;}
  function u32(b,p){return (b[p]|b[p+1]<<8|b[p+2]<<16|b[p+3]<<24)>>>0;}
  function inflateRaw(input, expected) {
    if(expected<0 || expected>48*1024*1024)throw Error('Слишком большой XML-файл внутри Excel');
    const bytes=tinf_uncompress(input,new Uint8Array(expected));
    if(bytes.length!==expected)throw Error('Размер распакованных данных XLSX не совпадает');
    return bytes;
  }
  function archive(buffer){
    const b=new Uint8Array(buffer);
    if(b.length<22||b.length>80*1024*1024)throw Error('Неверный или слишком большой файл XLSX');
    let end=-1;
    for(let i=b.length-22;i>=Math.max(0,b.length-65557);i--)if(u32(b,i)===0x06054b50){end=i;break;}
    if(end<0)throw Error('Файл не похож на XLSX (ZIP)');
    const total=u16(b,end+10),offset=u32(b,end+16),entries=new Map();let expandedTotal=0;
    if(total>3000||offset>=b.length)throw Error('Слишком сложный XLSX');
    let p=offset;
    for(let i=0;i<total;i++){
      if(u32(b,p)!==0x02014b50)throw Error('Повреждённая таблица файлов XLSX');
      const method=u16(b,p+10),size=u32(b,p+20),expanded=u32(b,p+24);
      const nameLen=u16(b,p+28),extra=u16(b,p+30),comment=u16(b,p+32),loc=u32(b,p+42);
      const name=utf8.decode(b.subarray(p+46,p+46+nameLen));
      expandedTotal+=expanded;
      if(expanded>48*1024*1024||expandedTotal>192*1024*1024)throw Error('Превышен безопасный лимит распакованных данных XLSX (48 МБ на компонент, 192 МБ на книгу)');
      entries.set(name,{method,size,expanded,loc});
      p+=46+nameLen+extra+comment;
    }
    return function load(name,optional){
      const f=entries.get(name);if(!f){if(optional)return null;throw Error('Не найден компонент XLSX: '+name);}
      if(f.loc+30>b.length||u32(b,f.loc)!==0x04034b50)throw Error('Повреждён XLSX');
      const off=f.loc+30+u16(b,f.loc+26)+u16(b,f.loc+28);
      if(off+f.size>b.length)throw Error('Неверный размер данных XLSX');
      if(f.method===0&&f.size!==f.expanded)throw Error('Неверный размер несжатого компонента XLSX');
      const data=b.subarray(off,off+f.size);
      const result=f.method===0?data:f.method===8?inflateRaw(data,f.expanded):null;
      if(!result)throw Error('Неподдерживаемое сжатие XLSX');
      return utf8.decode(result);
    };
  }
  function parseXml(text){
    const doc=new DOMParser().parseFromString(text,'application/xml');
    if(doc.getElementsByTagName('parsererror').length)throw Error('Повреждён XML внутри Excel');
    return doc;
  }
  function nodes(node,tag){return Array.from(node.getElementsByTagNameNS('*',tag));}
  function first(node,tag){return node.getElementsByTagNameNS('*',tag)[0];}
  function cellValue(cell,strings){
    const kind=cell.getAttribute('t')||'n',v=first(cell,'v');
    if(kind==='inlineStr'){
      const inline=first(cell,'is');return inline?nodes(inline,'t').map(x=>x.textContent).join(''):null;
    }
    if(!v)return null;
    const raw=v.textContent||'';
    if(kind==='s')return strings[Number(raw)]??'';
    if(kind==='str'||kind==='d')return raw;
    if(kind==='e')return v?.textContent||'#ERROR!';
    if(kind==='b')return raw==='1';
    if(raw.trim()==='')return null;
    const n=Number(raw);return Number.isFinite(n)?n:raw;
  }
  function sheetRows(load,path,strings,budget,date1904,dateStyles){
    const doc=parseXml(load(path)),data=first(doc,'sheetData');
    if(!data)return [];
    const table=[];table['!dateCells']=new Set();
    const rows=nodes(data,'row');
    if(rows.length>60000)throw Error('Слишком много строк в листе Excel');
    for(const row of rows){
      const index=Number(row.getAttribute('r')||table.length+1)-1;
      if(index<0||index>59999)throw Error('Неверный номер строки');
      const result=[];
      for(const cell of nodes(row,'c')){
        const ref=cell.getAttribute('r')||'';
        const match=/^([A-Z]+)[0-9]+$/.exec(ref);if(!match)continue;
        let c=0;for(const ch of match[1])c=c*26+ch.charCodeAt(0)-64;c--;
        if(c<0||c>=2048)throw Error('Лист Excel содержит столбцы за пределом безопасного лимита 2048');
        if(++budget.cells>1500000)throw Error('Книга Excel превышает безопасный лимит 1 500 000 ячеек листов, включая пустые оформленные ячейки. Удалите ненужные пустые строки и столбцы в копии файла или разделите книгу.');
        const value=cellValue(cell,strings);
        result[c]=value;
        if(value===null&&first(cell,'f'))budget.uncachedFormulaCells++;
        else if(value===null||typeof value==='string'&&value.trim()==='')budget.emptyCells++;
        else budget.filledCells++;
        if(cell.getAttribute('t')==='d'||typeof value==='number'&&dateStyles.has(Number(cell.getAttribute('s')||0)))table['!dateCells'].add(index+':'+c);
      }
      table[index]=result;
    }
    const merges=nodes(doc,'mergeCell');if(merges.length>20000)throw Error('Слишком много объединённых ячеек в листе (лимит 20 000)');
    table['!merges']=merges.map(node=>node.getAttribute('ref')).filter(Boolean);
    table['!date1904']=date1904;
    return table;
  }
  function read(input){
    const load=archive(input);
    const workbook=parseXml(load('xl/workbook.xml'));
    const relDoc=parseXml(load('xl/_rels/workbook.xml.rels'));
    const rels=new Map();
    for(const rel of nodes(relDoc,'Relationship'))rels.set(rel.getAttribute('Id'),rel.getAttribute('Target'));
    const sharedXml=load('xl/sharedStrings.xml',true);
    const strings=sharedXml?nodes(parseXml(sharedXml),'si').map(si=>nodes(si,'t').map(x=>x.textContent).join('')):[];
    const styleXml=load('xl/styles.xml',true),dateStyles=new Set();
    if(styleXml){const styles=parseXml(styleXml),custom=new Map(nodes(styles,'numFmt').map(node=>[Number(node.getAttribute('numFmtId')),node.getAttribute('formatCode')||'']));
      nodes(first(styles,'cellXfs')||styles,'xf').forEach((node,index)=>{const id=Number(node.getAttribute('numFmtId'));const format=(custom.get(id)||'').replace(/"[^"]*"|\[[^\]]*\]|[\\_*]./g,'');if(id>=14&&id<=17||id===22||/[dy]/i.test(format))dateStyles.add(index);});}
    const SheetNames=[],Sheets=Object.create(null),budget={cells:0,filledCells:0,emptyCells:0,uncachedFormulaCells:0};
    const date1904=['1','true'].includes(first(workbook,'workbookPr')?.getAttribute('date1904'));
    for(const sheet of nodes(workbook,'sheet')){
      const name=sheet.getAttribute('name');
      const rel=sheet.getAttribute('r:id')||sheet.getAttributeNS('http://schemas.openxmlformats.org/officeDocument/2006/relationships','id');
      const target=rels.get(rel);
      if(!name||!target)continue;
      const path=target.startsWith('/')?target.slice(1):target.startsWith('xl/')?target:'xl/'+target.replace(/^\.?\//,'');
      SheetNames.push(name);Sheets[name]=sheetRows(load,path,strings,budget,date1904,dateStyles);
    }
    if(!SheetNames.length)throw Error('В Excel не найдены листы');
    return {SheetNames,Sheets,readStats:budget};
  }
  window.XLSX={read,utils:{sheet_to_json:(sheet)=>sheet}};
})();
