"""Shared layout handling for the canonical parser and its generator."""


class LayoutError(ValueError):
    pass


class HeaderLayout:
    """Function headers continue before `=` without opening a statement block."""

    def _process(self, stream):
        def headers():
            header = False
            previous = None
            for token in stream:
                if token.type == self.NL_type and header and self.paren_level == 0:
                    width = len(token.rsplit('\n', 1)[-1])
                    if width <= self.indent_level[-1]:
                        raise LayoutError('A continued function header needs deeper indentation')
                    continue
                if token.type == 'DEF' or (previous == 'FUNCTION' and token.type == 'LPAR'):
                    header = True
                elif token.type == 'EQUAL' and self.paren_level == 0:
                    header = False
                previous = token.type
                yield token

        yield from super()._process(headers())
