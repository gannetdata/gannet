{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{% materialization nothing, default -%}
  {% call statement('main') -%}
    {{ sql }}
  {%- endcall %}
  {{ adapter.commit() }}
  {{ return({'relations': []}) }}
{% endmaterialization %}
