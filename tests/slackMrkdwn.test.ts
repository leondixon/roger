import { GlobalRegistrator } from '@happy-dom/global-registrator';
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { mountSlackMrkdwn, readSlackMrkdwn, renderSlackBlocks } from '../src/lib/slackMrkdwn';

const PEOPLE = [
  { id: 'U1', name: 'Sam' },
  { id: 'U2', name: 'Sam Smith' },
  { id: 'U3', name: 'Zoë (ops)' }
];
const ZWSP = '\u200B';

const html = (text: string, mentions: unknown = PEOPLE) =>
  renderSlackBlocks(text, mentions)
    .map((b) => b.html)
    .join('|')
    .replaceAll(ZWSP, '');
const source = (blocks: { joiner: string; src: string }[]) => blocks.map((b) => b.joiner + b.src).join('');

const CORPUS = [
  '',
  '\n',
  '\n\n\n',
  'plain',
  'a\n\n\nb\n',
  '*bold* _italic_ ~strike~ `code`',
  '*_both_* **not** snake_case_name 2 * 3 * 4',
  '> quoted\n>tight\n&gt; entity quote\n>\n> ',
  '- one\n* two\n• three\n12. four\n  - nested',
  '```\ncode\n```',
  '```code```',
  '```\n\ncode\n\n\n```',
  'a```x```b',
  'a ```x\ny``` b\nc',
  '```a``````b```',
  '```a```\n```b```',
  '```a```\n\n```b```\n',
  '\n```a```',
  '``` unclosed\n*bold*',
  '````a````',
  '<https://x.io|label> <https://x.io> <mailto:a@b.co|a@b.co>',
  '<!here> <!channel|channel> <!everyone> <@U1> <@U9|Bo> <#C1|general> <#C2>',
  '@Sam Smith and @Sam, @Samuel, a@Sam, @Zoë (ops)!',
  'see https://x.io/a_b?c=1&amp;d=2, (https://y.io/(z)).',
  '[label](https://x.io)',
  '&amp; &lt;b&gt; &amp;lt; & < > "quotes" \'single\'',
  '<javascript:alert(1)> <script>alert(1)</script> <<https://x.io>>',
  '\u00a0spaced  \t out ',
  `zero${ZWSP}width`,
  '`<https://x.io>` *<https://x.io|y>* `@Sam`'
];

describe('renderSlackBlocks', () => {
  test('keeps every byte of the source across blocks', () => {
    for (const text of CORPUS) expect(source(renderSlackBlocks(text, PEOPLE))).toBe(text);
  });

  test('keeps every byte of randomly assembled drafts', () => {
    const atoms = ['a', ' ', '\n', '```', '`', '*', '_', '~', '>', '<', '|', '- ', '&amp;', '@Sam', 'https://x.io'];
    let seed = 7;
    const next = () => (seed = (seed * 48271) % 2147483647);
    for (let run = 0; run < 2000; run++) {
      const text = Array.from({ length: next() % 16 }, () => atoms[next() % atoms.length]).join('');
      expect(source(renderSlackBlocks(text, PEOPLE))).toBe(text);
    }
  });

  test('splits lines, quotes, lists and fences', () => {
    const blocks = renderSlackBlocks('a\n> q\n- l\n```\nc\n```\n\nz');
    expect(blocks.map((b) => [b.kind, b.joiner])).toEqual([
      ['line', ''],
      ['quote', '\n'],
      ['list', '\n'],
      ['code', '\n'],
      ['line', '\n'],
      ['line', '\n']
    ]);
    expect(blocks.map((b) => b.html)).toEqual(['a', 'q', '- l', 'c', '<br>', 'z']);
    expect(renderSlackBlocks('&gt;q')[0]).toMatchObject({ kind: 'quote', html: 'q' });
    expect(renderSlackBlocks('a```x```> b').map((b) => [b.kind, b.joiner])).toEqual([
      ['line', ''],
      ['code', ''],
      ['line', '']
    ]);
  });

  test('formats emphasis the way Slack does', () => {
    expect(html('*b* _i_ ~s~')).toBe('<b>b</b> <i>i</i> <s>s</s>');
    expect(html('*_x_* _*y*_ ~*z w*~')).toBe('<b><i>x</i></b> <i><b>y</b></i> <s><b>z w</b></s>');
    expect(html('(*a*), "_b_".')).toBe('(<b>a</b>), &quot;<i>b</i>&quot;.');
    for (const literal of [
      '**bold**',
      '__init__',
      '~~x~~',
      'snake_case_name',
      '2 * 3 * 4',
      'a*b*c',
      '* a *',
      '*open',
      '*a\nb*'
    ]) {
      expect(html(literal)).not.toMatch(/<[bis]>/);
    }
    expect(html('* item *bold*')).toBe('* item <b>bold</b>');
  });

  test('formats nothing inside code', () => {
    expect(html('`*a* <!here> @Sam https://x.io &lt;`')).toBe(
      '<code>*a* &lt;!here&gt; @Sam https://x.io &lt;</code>'
    );
    expect(html('```*a* &amp; <b>```')).toBe('*a* &amp; &lt;b&gt;');
    expect(html('``` `a`')).toBe('``` <code>a</code>');
  });

  test('drops one newline inside each end of a fence from the display only', () => {
    expect(html('```\n\na\n\n```')).toBe('\na\n<br>');
    expect(html('```\n```')).toBe('<br>');
  });

  test('renders links only for http, https and mailto', () => {
    expect(html('<https://x.io/?a=1&amp;b=2|A &amp; B>')).toBe(
      '<a href="https://x.io/?a=1&amp;b=2" target="_blank" rel="noopener noreferrer" contenteditable="false" data-smk-src="&lt;https://x.io/?a=1&amp;amp;b=2|A &amp;amp; B&gt;">A &amp; B</a>'
    );
    expect(html('<mailto:a@b.co>')).toContain('>a@b.co</a>');
    for (const bad of ['<javascript:alert(1)>', '<data:text/html,x|y>', '<ftp://x.io>', '&lt;x&gt;']) {
      expect(html(bad)).not.toContain('<a ');
    }
  });

  test('links bare URLs without their trailing punctuation', () => {
    const hrefs = (text: string) => [...html(text).matchAll(/href="([^"]*)"/g)].map((m) => m[1]);
    expect(hrefs('https://x.io/a. https://x.io/b, (https://x.io/c) https://x.io/(d)!')).toEqual([
      'https://x.io/a',
      'https://x.io/b',
      'https://x.io/c',
      'https://x.io/(d)'
    ]);
    expect(html('_https://x.io_')).toStartWith('<i><a ');
    expect(hrefs('[l](https://x.io/e) https://x.io/f_')).toEqual(['https://x.io/e', 'https://x.io/f_']);
    expect(hrefs('http://... foohttps://x.io')).toEqual([]);
  });

  test('shows Slack mentions and the names the backend will restore', () => {
    const shown = (text: string) => [...html(text).matchAll(/<span[^>]*>([^<]*)<\/span>/g)].map((m) => m[1]);
    expect(shown('<!here> <!channel|x> <!everyone> <@U1> <@U9|Bo> <@U9> <#C1|general>')).toEqual([
      '@here',
      '@channel',
      '@everyone',
      '@Sam',
      '@Bo',
      '@U9',
      '#general'
    ]);
    expect(shown('@Sam Smith, @Sam! @Zoë (ops)')).toEqual(['@Sam Smith', '@Sam', '@Zoë (ops)']);
    expect(shown('@Samuel x@Sam é@Sam _@Sam @Nobody')).toEqual([]);
    expect(html('@Sam', 'junk')).toBe('@Sam');
    expect(html('@Sam', [null, { id: 1, name: 'Sam' }, { id: 'U', name: '' }])).toBe('@Sam');
    expect(html('*@Sam*')).toStartWith('<b><span ');
  });

  test('gives the caret somewhere to go beside atomic nodes', () => {
    expect(renderSlackBlocks('@Sam', PEOPLE)[0].html).toMatch(/^\u200B<span.*<\/span>\u200B$/);
    expect(renderSlackBlocks('*`a`*')[0].html).toBe(`<b><code>a</code></b>${ZWSP}`);
    expect(renderSlackBlocks('a `b` c')[0].html).toBe('a <code>b</code> c');
  });

  test('cannot be made to inject markup', () => {
    const hostile = [
      '<script>alert(1)</script>',
      '<img src=x onerror=alert(1)>',
      '<https://x.io/"onmouseover="alert(1)|<img>>',
      'https://x.io/"onmouseover="alert(1)',
      '<https://x.io|"><img src=x>',
      '<@U1|<img>>',
      '<#C1|"onclick="x>',
      '```</pre><img src=x>```',
      '`</code><img>`',
      '\uFDD0L0\uFDD1 <https://x.io> \uFDD0C9\uFDD1'
    ];
    const allowed = /^<\/?(?:b|i|s|code|br|a|span)\b/;
    const attributes = /\s(?:href|target|rel|contenteditable|data-smk-src|class)="[^"<>]*"/g;
    for (const text of hostile) {
      for (const tag of html(text).match(/<[^>]*>/g) ?? []) {
        expect(tag).toMatch(allowed);
        expect(tag.replace(attributes, '')).toMatch(/^<\/?[a-z]+>$/);
      }
      expect(source(renderSlackBlocks(text))).toBe(text);
    }
  });
});

describe('mounted editor', () => {
  beforeAll(() => GlobalRegistrator.register());
  afterAll(async () => {
    if (GlobalRegistrator.isRegistered) await GlobalRegistrator.unregister();
  });

  function mount(text: string) {
    const root = document.createElement('div');
    mountSlackMrkdwn(root, text, PEOPLE);
    return root;
  }
  const block = (root: HTMLElement, index: number) => root.children[index] as HTMLElement;
  function element(markup: string) {
    const host = document.createElement('div');
    host.innerHTML = markup;
    return host.firstElementChild as HTMLElement;
  }
  const typedLine = (text: string) => {
    const line = element('<div class="smk-line"></div>');
    line.textContent = text;
    return line;
  };
  const edited = (markup: string) => {
    const root = document.createElement('div');
    root.innerHTML = markup;
    return readSlackMrkdwn(root);
  };

  test('builds one element per block', () => {
    const root = mount('a\n> q\n- l\n\n```c```');
    expect(Array.from(root.children, (e) => `${e.tagName}.${e.className}`)).toEqual([
      'DIV.smk-line',
      'DIV.smk-line smk-quote',
      'DIV.smk-line smk-list',
      'DIV.smk-line',
      'PRE.smk-code'
    ]);
    expect(block(root, 3).innerHTML).toBe('<br>');
  });

  test('reads an untouched draft back byte for byte', () => {
    for (const text of CORPUS) expect(readSlackMrkdwn(mount(text))).toBe(text);
  });

  test('re-serialises a touched draft into the same display', () => {
    for (const text of CORPUS) {
      const root = mount(text);
      for (const child of Array.from(root.children)) child.append('');
      for (const child of Array.from(root.children)) child.append(document.createElement('span'));
      const shape = (value: string) =>
        renderSlackBlocks(value, PEOPLE).map((b) => [
          b.kind,
          b.html.replace(/ data-smk-src="[^"]*"/g, '').replaceAll(ZWSP, '').replaceAll('\u00a0', ' ')
        ]);
      expect(shape(readSlackMrkdwn(root))).toEqual(shape(text));
    }
  });

  test('leaves every other block byte-identical when one line changes', () => {
    const text = '>tight\n&gt; x &amp; y\n**lit**\na ```x``` b\n<https://x.io|l>\nlast';
    const root = mount(text);
    block(root, 2).textContent = 'changed';
    expect(readSlackMrkdwn(root)).toBe(text.replace('**lit**', 'changed'));
    block(root, 5).textContent = ' b!';
    expect(readSlackMrkdwn(root)).toBe(text.replace('**lit**', 'changed').replace('``` b', '``` b!'));
  });

  test('writes formatting added in the editor', () => {
    const root = mount('hello world');
    block(root, 0).innerHTML = '<b>hello </b><i> wor</i><s>ld</s>';
    expect(readSlackMrkdwn(root)).toBe('*hello*  _wor_~ld~');
    expect(edited('<div><strong><b>a</b></strong> <em>b</em> <del>c</del> <strike>d</strike></div>')).toBe(
      '*a* _b_ ~c~ ~d~'
    );
    expect(edited('<div><span style="font-weight: bold">a</span> <span style="font-weight: 700">b</span></div>')).toBe(
      '*a* *b*'
    );
    expect(edited('<div><b>a</b><b>b</b></div>')).toBe('*ab*');
    expect(edited('<div>x<b></b><b> </b><code></code><u>y</u><font>z</font></div>')).toBe('x yz');
    expect(edited('<div><b><i>a</i></b></div>')).toBe('*_a_*');
    expect(edited('<div><b>a<br>b</b></div>')).toBe('*a*\n*b*');
    expect(edited('<div><code>a*b</code></div>')).toBe('`a*b`');
    expect(edited('<div>typed *x* _y_</div>')).toBe('typed *x* _y_');
  });

  test('handles an Enter split, including cloned and bare elements', () => {
    const root = mount('- one two\n> quote\n```x```tail');
    block(root, 0).textContent = '- one';
    block(root, 0).after(element('<div class="smk-line smk-list">two</div>'));
    expect(readSlackMrkdwn(root)).toBe('- one\ntwo\n> quote\n```x```tail');
    const quote = block(root, 2);
    quote.after(quote.cloneNode(true));
    expect(readSlackMrkdwn(root)).toBe('- one\ntwo\n> quote\n> quote\n```x```tail');
    root.append(element('<div><br></div>'), element('<div>end</div>'));
    expect(readSlackMrkdwn(root)).toBe('- one\ntwo\n> quote\n> quote\n```x```tail\n\nend');
  });

  test('keeps mentions and links atomic', () => {
    const root = mount('hi @Sam Smith and <!here>\nnext @Sam');
    block(root, 0).querySelector('[data-smk-src]')!.remove();
    expect(readSlackMrkdwn(root)).toBe('hi  and <!here>\nnext @Sam');
    block(root, 0).append(' <3 &');
    expect(readSlackMrkdwn(root)).toBe('hi  and <!here> &lt;3 &\nnext @Sam');
  });

  test('escapes typed text so it displays as typed', () => {
    for (const [value, expected] of [
      ['a < b > c & d', 'a &lt; b > c & d'],
      ['&lt; &gt; &amp;', '&amp;lt; &amp;gt; &amp;amp;'],
      ['<!channel>', '&lt;!channel>']
    ]) {
      const root = mount('x');
      block(root, 0).textContent = value;
      expect(readSlackMrkdwn(root)).toBe(expected);
      expect(readSlackMrkdwn(mount(expected))).toBe(expected);
    }
    const split = mount('x');
    block(split, 0).replaceChildren('&', 'lt;');
    expect(readSlackMrkdwn(split)).toBe('&amp;lt;');
  });

  test('edits code blocks in their own fence style', () => {
    for (const [text, body, expected] of [
      ['a ```x``` b', 'y < z', 'a ```y &lt; z``` b'],
      ['```\nx\n```', 'y', '```\ny\n```'],
      ['```x```', 'y\nz', '```y\nz```'],
      ['```x```', '', '```\n\n```']
    ]) {
      const root = mount(text);
      const pre = root.querySelector('pre')!;
      pre.textContent = body;
      expect(readSlackMrkdwn(root)).toBe(expected);
    }
  });

  test('treats only the placeholder newline Chrome adds as invisible', () => {
    const read = (markup: string) => {
      const root = mount('```\nx\n```');
      root.querySelector('pre')!.innerHTML = markup;
      return readSlackMrkdwn(root);
    };
    expect(read('a\n\n')).toBe('```\na\n\n```');
    expect(read('a\n<br>')).toBe('```\na\n\n```');
    expect(read('a<br>')).toBe('```\na\n```');
    expect(read('a\n')).toBe('```\na\n\n```');
    expect(edited('<div>a<br></div><div><br></div><div>b&nbsp;c</div>')).toBe('a\n\nb c');
    expect(edited('<div>a<br><br></div>')).toBe('a\n');

    const root = mount('```\na\n\n```');
    root.querySelector('pre')!.prepend('!');
    expect(readSlackMrkdwn(root)).toBe('```\n!a\n\n```');
  });

  test('deletes and inserts blocks around a mid-line fence', () => {
    const text = 'a```x```b';
    let root = mount(text);
    block(root, 1).remove();
    expect(readSlackMrkdwn(root)).toBe('a\nb');

    root = mount(text);
    block(root, 0).remove();
    expect(readSlackMrkdwn(root)).toBe('```x```b');

    root = mount(text);
    block(root, 0).after(typedLine('new'));
    expect(readSlackMrkdwn(root)).toBe('a\nnew\n```x```b');

    root = mount(text);
    root.prepend(typedLine('new'));
    expect(readSlackMrkdwn(root)).toBe('new\na```x```b');

    root = mount(text);
    block(root, 0).after('');
    expect(readSlackMrkdwn(root)).toBe(text);
  });

  test('reads loose nodes, nested divs and an emptied root', () => {
    expect(edited('a <b>b</b><div>c</div>d<br>e')).toBe('a *b*\nc\nd\ne');
    expect(edited('<div>a<div>b</div><div><br></div></div>')).toBe('a\nb\n');
    expect(edited('<div class="smk-line smk-quote">a<div>b<br>c</div></div>')).toBe('> a\n> b\n> c');
    expect(edited('a<br>')).toBe('a');
    for (const empty of ['', '<br>', '<div><br></div>', '<div><div><br></div></div>']) {
      expect(edited(empty)).toBe('');
    }
    const root = mount('a\nb');
    root.replaceChildren();
    expect(readSlackMrkdwn(root)).toBe('');
  });

  test('keeps a group ping when its line is edited', () => {
    const root = mount('Hi <!subteam^S01|@ops> team');
    expect(root.textContent).toBe('Hi @ops team');
    block(root, 0).append('!');
    expect(readSlackMrkdwn(root)).toBe('Hi <!subteam^S01|@ops> team!');
  });

  test('replaces the previous draft on remount', () => {
    const root = mount('a\nb');
    mountSlackMrkdwn(root, 'c');
    expect(root.children).toHaveLength(1);
    expect(readSlackMrkdwn(root)).toBe('c');
  });
});
